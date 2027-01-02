#![allow(clippy::cast_lossless)] // small integer sample counts
#![allow(clippy::manual_assert_eq)] // whole drawings compared: their Debug text is no diff to read

use super::*;
use crate::eval::form;
use crate::eval::label::{curve_natural, form_turns, surface_natural};
use crate::eval::SurfaceEval;
use crate::math::det;

/// The kinds a body is built from: the evaluator's curves and surfaces and the body's parts.
mod k {
    pub(super) use crate::eval::label::Natural;
    pub(super) use crate::eval::{Curve, Frame, Surface};
    pub(super) use crate::hlr::body::{Brep, Edge, Face, Loop, OrientedEdge, Vertex};
}

#[test]
fn a_descending_silhouette_keeps_the_gaps_between_covered_jog_spans() {
    let clip = SilhouetteClip::new(
        Vec3::new(37., 2., 0.),
        Vec3::new(37., 38., 0.),
        Vec3::Z,
        vec![[2., 4.], [6., 8.]],
        1e-6,
    )
    .unwrap();
    let a = Vec3::new(37., 10., 10.);
    let b = Vec3::new(37., 10., 0.);
    // z = 10 (1 - t), so the covered heights remove t = 0.2..0.4 and 0.6..0.8.
    let ranges = vec![[0., 0.5], [0.55, 1.]];
    assert_eq!(
        clip.remaining(a, b, ranges),
        vec![[0., 0.2], [0.4, 0.5], [0.55, 0.6], [0.8, 1.]],
    );
}

/// Worker threads for the tests: the kernel starts none itself.
struct Threads;

impl Workers for Threads {
    fn run(&self, count: usize, work: &(dyn Fn() + Sync)) -> bool {
        std::thread::scope(|scope| {
            // A test that asks for workers must get them: falling back to the calling thread
            // would let a worker test pass without workers.
            let started: Vec<_> = (0..count)
                .map(|_| {
                    std::thread::Builder::new()
                        .spawn_scoped(scope, work)
                        .expect("a test worker thread")
                })
                .collect();
            let any = !started.is_empty();
            for worker in started {
                // A panic is the kernel's to report: the worker's items are missing.
                let _ = worker.join();
            }
            any
        })
    }
}

/// The tests' hidden lines, on as many threads as `opts` asks for.
fn hidden_lines(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Drawing, HlrError> {
    hidden_lines_on(defs, scene, view, opts, cancel, &Threads)
}

/// The tests' worker context, on as many threads as `opts` asks for.
fn context<'a>(
    defs: &'a [Prepared],
    scene: &'a [Placement],
    view: &View,
    opts: &Options,
    cancel: &'a (dyn Fn() -> bool + Sync),
) -> Result<Ctx<'a>, HlrError> {
    super::context(defs, scene, view, opts, cancel, &Threads)
}

/// The length of a screen point and the distance between two.
trait V2 {
    fn len(self) -> f64;
    fn dist(self, o: Self) -> f64;
}

impl V2 for Vec2 {
    fn len(self) -> f64 {
        self.length()
    }
    fn dist(self, o: Vec2) -> f64 {
        self.distance(o)
    }
}

/// The point at `t` of the rational Bézier with homogeneous control points `ctrl` (de Casteljau).
fn bezier_point(ctrl: &[[f64; 4]], t: f64) -> Option<Vec3> {
    let mut h = ctrl.to_vec();
    while h.len() > 1 {
        h = h
            .windows(2)
            .map(|w| [0, 1, 2, 3].map(|c| w[0][c] + (w[1][c] - w[0][c]) * t))
            .collect();
    }
    h.first().and_then(spline::project)
}

// The fixtures below write a body as data: shells each with their own vertices, edges and faces,
// curves and surfaces carrying their bounds, edges numbered as the fixture likes. `Brep::body`
// makes the kernel body of it, in the order the portable record of it would have, which
// `prepare` here hands to the real one.

#[derive(Clone)]
struct Brep {
    shells: Vec<Shell>,
}

#[derive(Clone)]
struct Shell {
    vertices: Vec<[f64; 3]>,
    edges: Vec<Edge>,
    faces: Vec<Face>,
}

#[derive(Clone)]
struct Edge {
    vertices: [u32; 2],
    curve: Curve,
}

#[derive(Clone)]
struct Face {
    loops: Vec<Vec<EdgeUse>>,
    surface: Surface,
    forward: bool,
}

#[derive(Clone, Copy)]
struct EdgeUse {
    edge: u32,
    forward: bool,
}

#[derive(Clone)]
enum Curve {
    Line {
        start: [f64; 3],
        end: [f64; 3],
    },
    CircleArc {
        frame: k::Frame,
        radius: f64,
        angle: [f64; 2],
    },
    Spline {
        knots: Vec<f64>,
        points: Vec<[f64; 3]>,
    },
    RationalSpline {
        knots: Vec<f64>,
        homogeneous: Vec<[f64; 4]>,
    },
    SurfaceIntersection {
        surfaces: [Box<Surface>; 2],
        leader: Box<Curve>,
        tolerance: f64,
    },
}

#[derive(Clone)]
enum Surface {
    Plane {
        origin: [f64; 3],
        u_axis: [f64; 3],
        v_axis: [f64; 3],
    },
    PlaneThrough {
        origin: [f64; 3],
        u_point: [f64; 3],
        v_point: [f64; 3],
    },
    Cylinder {
        frame: k::Frame,
        radius: f64,
        angle: [f64; 2],
        height: [f64; 2],
    },
    Cone {
        frame: k::Frame,
        radius_at_origin: f64,
        half_angle: f64,
        angle: [f64; 2],
        height: [f64; 2],
    },
    Sphere {
        frame: k::Frame,
        radius: f64,
        longitude: [f64; 2],
        latitude: [f64; 2],
    },
    Torus {
        frame: k::Frame,
        major_radius: f64,
        minor_radius: f64,
        longitude: [f64; 2],
        meridian: [f64; 2],
    },
    Spline {
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        points: Vec<Vec<[f64; 3]>>,
    },
    RationalSpline {
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        homogeneous: Vec<Vec<[f64; 4]>>,
    },
    /// A revolution as far as `angle`, its profile where it stands.
    Revolution {
        profile: Box<Curve>,
        origin: [f64; 3],
        axis: [f64; 3],
        angle: [f64; 2],
    },
    /// A whole revolution.
    PlacedRevolution {
        profile: Box<Curve>,
        origin: [f64; 3],
        axis: [f64; 3],
        matrix: [[f64; 4]; 4],
        forward: bool,
    },
}

const IDENTITY: [[f64; 4]; 4] = [
    [1., 0., 0., 0.],
    [0., 1., 0., 0.],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];

fn range(natural: k::Natural) -> [f64; 2] {
    match natural {
        k::Natural::Range(a, b) => [a, b],
        k::Natural::Periodic => [0., std::f64::consts::TAU],
    }
}

impl Curve {
    /// What the curve is, unbounded.
    fn label(&self) -> k::Curve {
        match self {
            Curve::Line { start, end } => k::Curve::Line {
                start: *start,
                end: *end,
            },
            Curve::CircleArc { frame, radius, .. } => k::Curve::Circle {
                frame: frame.clone(),
                radius: *radius,
            },
            Curve::Spline { knots, points } => k::Curve::Spline {
                knots: knots.clone(),
                points: points.clone(),
            },
            Curve::RationalSpline { knots, homogeneous } => k::Curve::RationalSpline {
                knots: knots.clone(),
                homogeneous: homogeneous.clone(),
            },
            Curve::SurfaceIntersection {
                surfaces,
                leader,
                tolerance,
            } => k::Curve::SurfaceIntersection {
                surfaces: [Box::new(surfaces[0].label()), Box::new(surfaces[1].label())],
                leader: Box::new(leader.label()),
                tolerance: *tolerance,
            },
        }
    }

    /// The curve's parameter range, the whole of it for a profile (a line from `start` to `end`).
    fn extent(&self) -> [f64; 2] {
        match self {
            Curve::Line { .. } => [0., 1.],
            Curve::CircleArc { angle, .. } => *angle,
            _ => range(curve_natural(&self.label())),
        }
    }

    /// The label, its NURBS form and the interval the edge's parameter runs over.
    fn parts(&self) -> (k::Curve, Option<k::Curve>, [f64; 2]) {
        let label = self.label();
        match self {
            Curve::CircleArc { angle, .. } => {
                let (form, interval) = form::curve(&label, *angle).expect("a circle's form");
                (label, Some(form), interval)
            }
            _ => (label, None, self.extent()),
        }
    }
}

impl Surface {
    /// What the surface is, unbounded.
    fn label(&self) -> k::Surface {
        match self {
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => k::Surface::Plane {
                origin: *origin,
                u_axis: *u_axis,
                v_axis: *v_axis,
            },
            Surface::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => k::Surface::PlaneThrough {
                origin: *origin,
                u_point: *u_point,
                v_point: *v_point,
            },
            Surface::Cylinder { frame, radius, .. } => k::Surface::Cylinder {
                frame: frame.clone(),
                radius: *radius,
            },
            Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
                ..
            } => k::Surface::Cone {
                frame: frame.clone(),
                radius_at_origin: *radius_at_origin,
                half_angle: *half_angle,
            },
            Surface::Sphere { frame, radius, .. } => k::Surface::Sphere {
                frame: frame.clone(),
                radius: *radius,
            },
            Surface::Torus {
                frame,
                major_radius,
                minor_radius,
                ..
            } => k::Surface::Torus {
                frame: frame.clone(),
                major_radius: *major_radius,
                minor_radius: *minor_radius,
                tube_start: 0.,
            },
            Surface::Spline {
                u_knots,
                v_knots,
                points,
            } => k::Surface::Spline {
                u_knots: u_knots.clone(),
                v_knots: v_knots.clone(),
                points: points.clone(),
            },
            Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            } => k::Surface::RationalSpline {
                u_knots: u_knots.clone(),
                v_knots: v_knots.clone(),
                homogeneous: homogeneous.clone(),
            },
            // A revolution from its profile, u the angle and v along the profile.
            Surface::Revolution {
                profile,
                origin,
                axis,
                ..
            } => k::Surface::PlacedRevolution {
                profile: Box::new(profile.label()),
                origin: *origin,
                axis: *axis,
                matrix: IDENTITY,
                forward: false,
            },
            Surface::PlacedRevolution {
                profile,
                origin,
                axis,
                matrix,
                forward,
            } => k::Surface::PlacedRevolution {
                profile: Box::new(profile.label()),
                origin: *origin,
                axis: *axis,
                matrix: *matrix,
                forward: *forward,
            },
        }
    }

    /// The bounds it carries, on its label.
    fn bounds(&self) -> [[f64; 2]; 2] {
        let turn = [0., std::f64::consts::TAU];
        match self {
            Surface::Cylinder { angle, height, .. } | Surface::Cone { angle, height, .. } => {
                [*angle, *height]
            }
            Surface::Sphere {
                longitude,
                latitude,
                ..
            } => [*longitude, *latitude],
            Surface::Torus {
                longitude,
                meridian,
                ..
            } => [*longitude, *meridian],
            Surface::Revolution { profile, angle, .. } => [*angle, profile.extent()],
            Surface::PlacedRevolution {
                profile,
                forward: true,
                ..
            } => [profile.extent(), turn],
            Surface::PlacedRevolution {
                profile,
                forward: false,
                ..
            } => [turn, profile.extent()],
            Surface::Spline { .. } | Surface::RationalSpline { .. } => {
                surface_natural(&self.label()).map(range)
            }
            // Nothing reads a plane's domain; this is around anything a fixture draws on one.
            Surface::Plane { .. } | Surface::PlaneThrough { .. } => [[-1e12, 1e12]; 2],
        }
    }

    /// The label, its NURBS form and the face's domain.
    fn parts(&self) -> (k::Surface, Option<k::Surface>, [[f64; 2]; 2]) {
        let (label, bounds) = (self.label(), self.bounds());
        match self {
            Surface::Plane { .. }
            | Surface::PlaneThrough { .. }
            | Surface::Spline { .. }
            | Surface::RationalSpline { .. } => (label, None, bounds),
            _ => {
                let (form, domain) = form::surface(&label, bounds).expect("a surface's form");
                (label, Some(form), domain)
            }
        }
    }
}

impl Brep {
    /// The kernel body of the fixture, and the fixture's number of each of its edges. Faces keep
    /// their order (shell by shell), so a face keeps its number; edges and vertices come in the
    /// portable record's canonical order, first appearance walking faces, loops and uses (a face
    /// its shell uses reversed walked from its loops' ends), then the edges no face uses, shell
    /// by shell; a vertex no edge has is left out. Hidden lines trace trims from the edges in 3D.
    fn body(&self) -> (k::Brep, Vec<usize>) {
        let (mut points, mut edges, mut faces, mut spans) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for s in &self.shells {
            let (base_edge, base_vertex) = (edges.len() as u32, points.len() as u32);
            spans.push(edges.len()..edges.len() + s.edges.len());
            points.extend_from_slice(&s.vertices);
            edges.extend(s.edges.iter().map(|e| Edge {
                vertices: e.vertices.map(|v| v + base_vertex),
                curve: e.curve.clone(),
            }));
            faces.extend(s.faces.iter().cloned().map(|mut f| {
                f.loops
                    .iter_mut()
                    .flatten()
                    .for_each(|u| u.edge += base_edge);
                f
            }));
        }
        let mut order: Vec<Option<u32>> = vec![None; edges.len()];
        let mut numbers: Vec<usize> = Vec::new();
        let mut walked = vec![false; edges.len()];
        let mut visit = |e: usize, order: &mut Vec<Option<u32>>| {
            if order[e].is_none() {
                order[e] = Some(numbers.len() as u32);
                numbers.push(e);
            }
        };
        for f in &faces {
            for l in &f.loops {
                for k in 0..l.len() {
                    let position = if f.forward { k } else { l.len() - 1 - k };
                    let u = l[position];
                    visit(u.edge as usize, &mut order);
                    walked[u.edge as usize] = true;
                }
            }
        }
        // Edges no face uses, shell by shell: its wires.
        for shell_edges in &spans {
            for e in shell_edges.clone().filter(|e| !walked[*e]) {
                visit(e, &mut order);
            }
        }
        let number = |e: u32| order[e as usize].expect("every edge is numbered");
        let mut vertex_order: Vec<Option<u32>> = vec![None; points.len()];
        let mut vertices = Vec::new();
        let mut edge_parts = Vec::new();
        for &e in &numbers {
            let (curve, nurbs, interval) = edges[e].curve.parts();
            for v in edges[e].vertices {
                vertex_order[v as usize].get_or_insert_with(|| {
                    vertices.push(k::Vertex {
                        point: points[v as usize],
                    });
                    vertices.len() as u32 - 1
                });
            }
            edge_parts.push(k::Edge {
                curve,
                nurbs,
                interval,
                tolerance: 0.,
            });
        }
        let face_parts = faces
            .iter()
            .map(|f| {
                let (surface, nurbs, domain) = f.surface.parts();
                let loops = f
                    .loops
                    .iter()
                    .map(|l| k::Loop::Edges {
                        edges: l
                            .iter()
                            .map(|u| k::OrientedEdge {
                                edge: number(u.edge),
                                forward: u.forward,
                            })
                            .collect(),
                    })
                    .collect();
                k::Face {
                    surface,
                    nurbs,
                    domain,
                    loops,
                    bound: 0.,
                }
            })
            .collect();
        (
            k::Brep {
                vertices,
                edges: edge_parts,
                faces: face_parts,
            },
            numbers,
        )
    }
}

/// The real `prepare_cancellable` on the fixture's body, its edges then back in the fixture's
/// numbering and its arcs on the angles the fixture counted them from (the kernel's are within a
/// turn of zero: `label::curve_interval`), which is what the assertions below speak of.
fn prepare_cancellable(
    b: &Brep,
    opts: &Options,
    cancel: &dyn Fn() -> bool,
) -> Result<Prepared, HlrError> {
    let (body, numbers) = b.body();
    let mut def = super::prepare_cancellable(&body, opts, cancel)?;
    let curves: Vec<&Curve> = b
        .shells
        .iter()
        .flat_map(|s| s.edges.iter().map(|e| &e.curve))
        .collect();
    let mut ordered: Vec<(usize, EdgeData)> = numbers
        .into_iter()
        .zip(std::mem::take(&mut def.edges))
        .collect();
    ordered.sort_by_key(|(n, _)| *n);
    for (n, e) in &mut ordered {
        if let (Curve::CircleArc { angle, .. }, C3::Arc { range, .. }) = (curves[*n], &mut e.curve)
        {
            let turns =
                ((angle[0] - range[0]) / std::f64::consts::TAU).round() * std::f64::consts::TAU;
            *range = [range[0] + turns, range[1] + turns];
        }
    }
    def.edges = ordered.into_iter().map(|(_, e)| e).collect();
    Ok(def)
}

fn prepare(b: &Brep, opts: &Options) -> Result<Prepared, HlrError> {
    prepare_cancellable(b, opts, &|| false)
}

/// A surface's chart over the bounds it carries.
fn chart(s: &Surface) -> S3 {
    S3::bounded(&s.label(), s.bounds()).unwrap()
}

/// An axis-aligned box with line edges and plane faces.
fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Brep {
    let corner = |i: usize| {
        [
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ]
    };
    let vertices: Vec<[f64; 3]> = (0..8).map(corner).collect();
    let pairs = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let edges: Vec<Edge> = pairs
        .iter()
        .map(|&(a, b)| Edge {
            vertices: [a as u32, b as u32],
            curve: Curve::Line {
                start: corner(a),
                end: corner(b),
            },
        })
        .collect();
    let cycle = |vs: [usize; 4]| -> Vec<EdgeUse> {
        (0..4)
            .map(|k| {
                let (a, b) = (vs[k], vs[(k + 1) % 4]);
                let (i, fwd) = pairs
                    .iter()
                    .enumerate()
                    .find_map(|(i, &(x, y))| {
                        (x == a && y == b)
                            .then_some((i, true))
                            .or_else(|| (x == b && y == a).then_some((i, false)))
                    })
                    .unwrap();
                EdgeUse {
                    edge: i as u32,
                    forward: fwd,
                }
            })
            .collect()
    };
    let plane = |o: usize, u: usize, v: usize| {
        let (o, u, v) = (corner(o), corner(u), corner(v));
        Surface::Plane {
            origin: o,
            u_axis: [u[0] - o[0], u[1] - o[1], u[2] - o[2]],
            v_axis: [v[0] - o[0], v[1] - o[1], v[2] - o[2]],
        }
    };
    let faces = vec![
        Face {
            loops: vec![cycle([0, 2, 3, 1])],
            surface: plane(0, 2, 1),
            forward: true,
        },
        Face {
            loops: vec![cycle([4, 5, 7, 6])],
            surface: plane(4, 5, 6),
            forward: true,
        },
        Face {
            loops: vec![cycle([0, 1, 5, 4])],
            surface: plane(0, 1, 4),
            forward: true,
        },
        Face {
            loops: vec![cycle([2, 6, 7, 3])],
            surface: plane(2, 6, 3),
            forward: true,
        },
        Face {
            loops: vec![cycle([0, 4, 6, 2])],
            surface: plane(0, 4, 2),
            forward: true,
        },
        Face {
            loops: vec![cycle([1, 3, 7, 5])],
            surface: plane(1, 3, 5),
            forward: true,
        },
    ];
    Brep {
        shells: vec![Shell {
            vertices,
            edges,
            faces,
        }],
    }
}

fn identity(body: usize, t: [f64; 3]) -> Placement {
    Placement {
        body,
        rotation: [
            Vec3::new(1., 0., 0.),
            Vec3::new(0., 1., 0.),
            Vec3::new(0., 0., 1.),
        ],
        translation: Vec3::new(t[0], t[1], t[2]),
    }
}

fn never() -> bool {
    false
}

#[test]
fn iso_cube_hides_the_three_back_edges() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let mut hidden = Vec::new();
    for l in &d.lines {
        let Source::Edge { edge, .. } = l.source else {
            panic!("a box has no silhouettes")
        };
        let states: Vec<_> = l.pieces.iter().map(|p| p.visibility).collect();
        assert!(
            states.windows(2).all(|w| w[0] == w[1]),
            "edge {edge} is split: {states:?}"
        );
        if states[0] == Visibility::Hidden {
            hidden.push(edge);
        }
    }
    hidden.sort_unstable();
    // The edges at the corner nearest the origin: (0,1), (0,2), (0,4).
    assert_eq!(hidden, vec![0, 4, 8], "{d:#?}");
}

#[test]
fn a_box_in_front_hides_the_middle_of_an_edge() {
    let back = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let front = prepare(
        &cuboid([0.5, -2., 0.25], [1.5, -1., 0.75]),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[back, front],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    // Edge 9 joins corners 1 (1,0,0) and 5 (1,0,1): t is z.
    let line = d
        .lines
        .iter()
        .find(|l| {
            l.placement == 0
                && l.source
                    == Source::Edge {
                        edge: 9,
                        tangent: false,
                    }
        })
        .unwrap();
    let got: Vec<([f64; 2], Visibility)> =
        line.pieces.iter().map(|p| (p.t, p.visibility)).collect();
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[1].1, Visibility::Hidden);
    assert!(
        (got[1].0[0] - 0.25).abs() < 1e-12 && (got[1].0[1] - 0.75).abs() < 1e-12,
        "{got:?}"
    );
    assert_eq!(
        (got[0].1, got[2].1),
        (Visibility::Visible, Visibility::Visible)
    );
}

/// `b`'s kernel body with every face's [`k::Face::bound`] set by `bound` (from its index).
fn bounded(b: &Brep, bound: impl Fn(usize) -> f64) -> k::Brep {
    let (mut body, _) = b.body();
    for (i, f) in body.faces.iter_mut().enumerate() {
        f.bound = bound(i);
    }
    body
}

/// A slab in front of an edge whose faces stand within ε of what they are: seen along +y, the
/// edge x = 1, y = 0, z in [0, 1] has the slab's near face 1 in front of it and its far face 2
/// (both square to the view, so a face within ε crosses the ray within ε of where it is drawn),
/// and the slab reaches 4 past the edge on every side. With ε = 1.5 the far face is still in
/// front for certain (2 > 1.5), with ε = 2.5 neither face is: the edge is uncertain, not hidden.
#[test]
fn a_face_within_its_bound_of_an_edge_does_not_hide_it_for_certain() {
    let back = || prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let slab = cuboid([-5., -2., -5.], [5., -1., 5.]);
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    for (eps, want) in [
        (0., Visibility::Hidden),
        (1.5, Visibility::Hidden),
        (2.5, Visibility::Uncertain),
    ] {
        let front = super::prepare(&bounded(&slab, |_| eps), &Options::default()).unwrap();
        let d = hidden_lines(
            &[back(), front],
            &[identity(0, [0.; 3]), identity(1, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        // Edge 9 joins corners 1 (1,0,0) and 5 (1,0,1).
        let got: Vec<Visibility> = edge_line(&d, 0, 9)
            .pieces
            .iter()
            .map(|p| p.visibility)
            .collect();
        assert!(
            !got.is_empty() && got.iter().all(|v| *v == want),
            "ε {eps}: {got:?}"
        );
    }
}

/// A cylinder's side within ε = 0.01 of what it is: its outline is drawn as the same exact lines
/// at x = ±10, now bounded by ε instead of analytic, in a drawing and on its own.
#[test]
fn a_silhouette_on_a_surface_within_its_bound_is_bounded_by_it() {
    let eps = 0.01;
    let def = super::prepare(
        &bounded(&cylinder(10., 30.), |i| if i == 0 { eps } else { 0. }),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(1., 0., -0.3), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        std::slice::from_ref(&def),
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let sil = silhouette_pieces(&d);
    assert!(!sil.is_empty());
    let alone = silhouettes(&def, &identity(0, [0.; 3]), &view, &Options::default()).unwrap();
    assert!(!alone.is_empty());
    let bounded = CurveAccuracy::Bounded {
        max_deviation_mm: eps,
    };
    let lines = sil
        .iter()
        .map(|p| (p.accuracy, &p.geometry))
        .chain(alone.iter().map(|s| (s.accuracy, &s.geometry)));
    for (accuracy, geometry) in lines {
        assert_eq!(accuracy, bounded);
        for g in geometry {
            let Seg2::Line { a, b } = *g else {
                panic!("a silhouette ruling is a line: {g:?}")
            };
            assert!(
                (a.x.abs() - 10.).abs() < 1e-12 && (a.x - b.x).abs() < 1e-12,
                "{g:?}"
            );
        }
    }
}

/// A ray that passes less than ε deep through a surface within ε of its face decides nothing:
/// seen along +y, a cylinder of radius 10 about z, its side within ε = 0.01, stands in front of
/// the edge x = 10 − δ, y = 20, z in [5, 25] (edge 9 of a box behind it). The edge's ray crosses
/// the side twice, 2√(r² − x²) apart, each crossing at |n · d| = √(1 − (x / r)²): their margins
/// ε / |n · d| add up to more than half that distance exactly where δ < ε (the depth). At
/// δ = 0.005 the edge is uncertain; at δ = 0.02 the side hides it, as it does at ε = 0.
#[test]
fn a_ray_passing_a_surface_less_than_its_bound_deep_decides_nothing() {
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    for (eps, depth, want) in [
        (0.01, 0.005, Visibility::Uncertain),
        (0.01, 0.02, Visibility::Hidden),
        (0., 0.005, Visibility::Hidden),
    ] {
        let x = 10. - depth;
        let back = prepare(
            &cuboid([x - 1., 20., 5.], [x, 21., 25.]),
            &Options::default(),
        )
        .unwrap();
        let side = super::prepare(
            &bounded(&cylinder(10., 30.), |i| if i == 0 { eps } else { 0. }),
            &Options::default(),
        )
        .unwrap();
        let d = hidden_lines(
            &[back, side],
            &[identity(0, [0.; 3]), identity(1, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        // Edge 9 joins corners 1 (x, 20, 5) and 5 (x, 20, 25).
        let got: Vec<Visibility> = edge_line(&d, 0, 9)
            .pieces
            .iter()
            .map(|p| p.visibility)
            .collect();
        assert!(
            !got.is_empty() && got.iter().all(|v| *v == want),
            "ε {eps}, depth {depth}: {got:?}"
        );
    }
}

/// The patch z = 0.0075 (x⁴ − 1) over x in [-2, 2], y in [-1, 1]: a quartic Bézier in x (its
/// control heights 0.0075 (16 (−1)^i − 1), the blossom of (4u − 2)⁴ at 0 and 1), linear in y.
fn quartic_dip() -> Brep {
    let z = |i: usize| 0.0075 * (if i % 2 == 0 { 16. } else { -16. } - 1.);
    let row = |y: f64| -> Vec<[f64; 3]> {
        [-2., -1., 0., 1., 2.]
            .iter()
            .enumerate()
            .map(|(i, x)| [*x, y, z(i)])
            .collect()
    };
    let knots = vec![0., 0., 0., 0., 0., 1., 1., 1., 1., 1.];
    let (near, far) = (row(-1.), row(1.));
    let p = [near[0], near[4], far[4], far[0]];
    let edges = vec![
        Edge {
            vertices: [0, 1],
            curve: Curve::Spline {
                knots: knots.clone(),
                points: near.clone(),
            },
        },
        Edge {
            vertices: [1, 2],
            curve: Curve::Line {
                start: p[1],
                end: p[2],
            },
        },
        Edge {
            vertices: [2, 3],
            curve: Curve::Spline {
                knots: knots.clone(),
                points: far.iter().rev().copied().collect(),
            },
        },
        Edge {
            vertices: [3, 0],
            curve: Curve::Line {
                start: p[3],
                end: p[0],
            },
        },
    ];
    let face = Face {
        loops: vec![(0..4).map(|e| uses(e, true)).collect()],
        surface: Surface::Spline {
            u_knots: knots,
            v_knots: vec![0., 0., 1., 1.],
            points: near.iter().zip(&far).map(|(a, b)| vec![*a, *b]).collect(),
        },
        forward: true,
    };
    Brep {
        shells: vec![Shell {
            vertices: p.to_vec(),
            edges,
            faces: vec![face],
        }],
    }
}

/// A ray that passes a freeform surface less than ε deep decides nothing, whatever the surface's
/// shape between its crossings: seen along −x, the edge x = −3, z = 0, y in [-0.5, 0.5] (edge 7
/// of a box) is behind [`quartic_dip`], whose z = 0 crossings at x = ±1 are 2 apart and which
/// dips only 0.0075 below the ray between them. With ε = 0.01 the face may be z + 0.01, above
/// z = 0 everywhere, and miss the ray: uncertain. With ε = 0.005 every face within it still dips
/// 0.0025 below z = 0 and crosses: hidden, as at ε = 0.
#[test]
fn a_ray_passing_a_freeform_surface_less_than_its_bound_deep_decides_nothing() {
    let view = View::new(Vec3::new(-1., 0., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let opts = Options {
        freeform: true,
        ..Options::default()
    };
    for (eps, want) in [
        (0.01, Visibility::Uncertain),
        (0.005, Visibility::Hidden),
        (0., Visibility::Hidden),
    ] {
        let back = prepare(&cuboid([-4., -0.5, -1.], [-3., 0.5, 0.]), &opts).unwrap();
        let dip = super::prepare(&bounded(&quartic_dip(), |_| eps), &opts).unwrap();
        let d = hidden_lines(
            &[back, dip],
            &[identity(0, [0.; 3]), identity(1, [0.; 3])],
            &view,
            &opts,
            &never,
        )
        .unwrap();
        // Edge 7 joins corners 5 (-3, -0.5, 0) and 7 (-3, 0.5, 0).
        let got: Vec<Visibility> = edge_line(&d, 0, 7)
            .pieces
            .iter()
            .map(|p| p.visibility)
            .collect();
        assert!(
            !got.is_empty() && got.iter().all(|v| *v == want),
            "ε {eps}: {got:?}"
        );
    }
}

/// A curve on a surface within `bound` of its face: an exact one is bounded by it, a bounded or
/// sampled one grows by it, and nothing changes at 0.
#[test]
fn a_curves_accuracy_widens_by_its_surfaces_bound() {
    let bounded = |d| CurveAccuracy::Bounded {
        max_deviation_mm: d,
    };
    let sampled = |d| CurveAccuracy::Sampled {
        max_sample_deviation_mm: d,
    };
    assert_eq!(widened(CurveAccuracy::Analytic, 0.25), bounded(0.25));
    assert_eq!(widened(bounded(0.5), 0.25), bounded(0.75));
    assert_eq!(widened(sampled(0.5), 0.25), sampled(0.75));
    for a in [CurveAccuracy::Analytic, bounded(0.5), sampled(0.5)] {
        assert_eq!(widened(a, 0.), a);
    }
}

/// A bound is a distance: a negative or non-finite one is refused.
#[test]
fn a_face_bound_that_is_no_distance_is_refused() {
    for eps in [-1e-9, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                super::prepare(
                    &bounded(&cuboid([0.; 3], [1.; 3]), |_| eps),
                    &Options::default()
                ),
                Err(HlrError::Invalid("face bound"))
            ),
            "{eps}"
        );
    }
}

#[test]
fn quadratic_roots_with_no_linear_term() {
    // A ray from inside a sphere, square to the radius at its start (b = 0): both roots.
    let mut roots = surface::quadratic(1., 0., -100.);
    roots.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(roots.len(), 2, "{roots:?}");
    assert!(
        (roots[0].0 + 10.).abs() < 1e-12 && (roots[1].0 - 10.).abs() < 1e-12,
        "{roots:?}"
    );
    let mut roots = surface::quadratic(1., -0., -100.);
    roots.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(
        (roots[0].0 + 10.).abs() < 1e-12 && (roots[1].0 - 10.).abs() < 1e-12,
        "{roots:?}"
    );
}

#[test]
fn a_torus_seen_along_its_axis_has_both_equator_silhouettes() {
    // A whole-meridian torus record: the outer equator sits where the closed profile's ends meet.
    let frame = k::Frame {
        origin: [0.; 3],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    let tau = std::f64::consts::TAU;
    let s = chart(&Surface::Torus {
        frame,
        major_radius: 20.,
        minor_radius: 5.,
        longitude: [0., tau],
        meridian: [0., tau],
    });
    let mut radii: Vec<f64> = s
        .rev_silhouette(Vec3::new(0., 0., -1.))
        .iter()
        .map(|(c, ..)| match c {
            C3::Arc { r, .. } => r[0],
            _ => panic!("circles expected"),
        })
        .collect();
    radii.sort_by(f64::total_cmp);
    assert_eq!(radii.len(), 2, "{radii:?}");
    assert!(
        (radii[0] - 15.).abs() < 1e-9 && (radii[1] - 25.).abs() < 1e-9,
        "{radii:?}"
    );
}

/// Seen square to its axis a torus's outline is its tube's circle turned to either side and the
/// two circles where the tube is level: every one exact, none traced (#27331).
#[test]
fn a_torus_seen_square_to_its_axis_has_its_tube_circles_exactly() {
    let frame = k::Frame {
        origin: [0.; 3],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    let tau = std::f64::consts::TAU;
    let s = chart(&Surface::Torus {
        frame,
        major_radius: 20.,
        minor_radius: 5.,
        longitude: [0., tau],
        meridian: [0., tau],
    });
    let mut circles: Vec<(f64, Vec3, f64)> = s
        .rev_silhouette(Vec3::new(0., 1., 0.))
        .iter()
        .map(|(c, dev, _)| match c {
            C3::Arc { o, r, .. } => (r[0], *o, *dev),
            _ => panic!("circles expected: {c:?}"),
        })
        .collect();
    circles.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(a.1.x.total_cmp(&b.1.x))
            .then(a.1.z.total_cmp(&b.1.z))
    });
    assert_eq!(circles.len(), 4, "{circles:?}");
    let want = [
        (5., [-20., 0.]),
        (5., [20., 0.]),
        (20., [0., -5.]),
        (20., [0., 5.]),
    ];
    for ((r, o, dev), (wr, wo)) in circles.iter().zip(want) {
        assert!(
            *dev == 0.
                && (r - wr).abs() < 1e-12
                && (o.x - wo[0]).abs() < 1e-12
                && o.y.abs() < 1e-12
                && (o.z - wo[1]).abs() < 1e-12,
            "{circles:?}"
        );
    }
}

#[test]
fn far_apart_bodies_do_not_merge_nearby_visible_edges() {
    // A 5 mm cube and a box 100 m away: coincidence is judged at the chords' own accuracy,
    // not at a fraction of the scene's size, so none of the cube's edges is taken as a duplicate.
    let near = prepare(&cuboid([0.; 3], [5.; 3]), &Options::default()).unwrap();
    let far = prepare(&cuboid([100_000.; 3], [100_001.; 3]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -0.7, -0.4), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[near, far],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let covered_visible = d
        .lines
        .iter()
        .filter(|l| l.placement == 0)
        .flat_map(|l| l.pieces.iter())
        .filter(|p| p.visibility == Visibility::Visible && p.covered)
        .count();
    assert_eq!(covered_visible, 0);
}

#[test]
fn a_thin_torus_tube_stops_a_ray() {
    // R 100, r 0.1: a ray across the tube meets it twice within 0.2 mm.
    let roots = surface::torus_roots(
        Vec3::new(100., -50., 0.),
        Vec3::new(0., 1., 0.),
        Vec3::new(0., 0., 1.),
        100.,
        0.1,
        [0., 200.],
    );
    assert!(
        roots.iter().filter(|(_, grazing)| !grazing).count() >= 2,
        "{roots:?}"
    );
}

#[test]
fn a_thin_tube_on_a_huge_torus_stops_a_ray() {
    // R 100 m, r 1 mm: inside the tube the implicit function stays far below a size^4 floor.
    // A radial ray from 5 mm inside the centre circle crosses the tube at 4 and 6 mm.
    let roots = surface::torus_roots(
        Vec3::new(100_000. - 5., 0., 0.),
        Vec3::new(1., 0., 0.),
        Vec3::new(0., 0., 1.),
        100_000.,
        1.,
        [0., 10.],
    );
    let hits: Vec<f64> = roots
        .iter()
        .filter(|(_, grazing)| !grazing)
        .map(|(l, _)| *l)
        .collect();
    // The implicit form cancels terms of 4e20 here: the roots are good to about 1e-6 mm.
    assert!(
        hits.len() == 2 && (hits[0] - 4.).abs() < 1e-5 && (hits[1] - 6.).abs() < 1e-5,
        "{roots:?}"
    );
}

#[test]
fn a_hair_thin_tube_on_a_kilometre_torus_stops_a_ray() {
    // R 1 km, r 0.1 mm (R/r = 1e7): roots at 0.9 and 1.1 mm, good to about 1e-4 mm here.
    let roots = surface::torus_roots(
        Vec3::new(1e6 - 1., 0., 0.),
        Vec3::new(1., 0., 0.),
        Vec3::new(0., 0., 1.),
        1e6,
        0.1,
        [0., 2.],
    );
    let hits: Vec<f64> = roots
        .iter()
        .filter(|(_, grazing)| !grazing)
        .map(|(l, _)| *l)
        .collect();
    assert!(
        hits.len() == 2 && (hits[0] - 0.9).abs() < 1e-3 && (hits[1] - 1.1).abs() < 1e-3,
        "{roots:?}"
    );
}

#[test]
fn a_ray_from_the_hole_crosses_a_thin_large_torus() {
    // R 4 m, r 0.01 mm, from the centre outward over 8 m: only the shell around the tube is sampled.
    let roots = surface::torus_roots(
        Vec3::new(0., 0., 0.),
        Vec3::new(1., 0., 0.),
        Vec3::new(0., 0., 1.),
        4000.,
        0.01,
        [0., 8000.],
    );
    let hits: Vec<f64> = roots
        .iter()
        .filter(|(_, grazing)| !grazing)
        .map(|(l, _)| *l)
        .collect();
    assert!(
        hits.len() == 2 && (hits[0] - 3999.99).abs() < 1e-6 && (hits[1] - 4000.01).abs() < 1e-6,
        "{roots:?}"
    );
}

#[test]
fn a_torus_seen_nearly_along_its_axis_keeps_its_silhouettes() {
    // Meridian starting off the equator and a view 1e-4 rad from the axis: the silhouette lives
    // in narrow profile intervals around the equators, which must not fall between samples.
    let frame = k::Frame {
        origin: [0.; 3],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    let tau = std::f64::consts::TAU;
    let shift = std::f64::consts::PI / 720.;
    let s = chart(&Surface::Torus {
        frame,
        major_radius: 1000.,
        minor_radius: 500.,
        longitude: [0., tau],
        meridian: [shift, shift + tau],
    });
    let d = Vec3::new(1e-4, 0., -1.).normalized().unwrap();
    let curves = s.rev_silhouette(d);
    // Both the outer (radius about 1500) and the inner (about 500) silhouettes are there.
    let radii: Vec<f64> = curves
        .iter()
        .flat_map(|(c, ..)| {
            let [t0, t1] = c.domain();
            (0..=8).map(move |i| c.at(t0 + (t1 - t0) * i as f64 / 8.))
        })
        .map(|p| det::hypot(p.x, p.y))
        .collect();
    assert!(
        radii.iter().any(|r| *r > 1400.) && radii.iter().any(|r| *r < 600.),
        "{radii:?}"
    );
}

#[test]
fn a_shallow_cut_through_a_torus_tube_is_found() {
    // R 20, r 5, a ray along the axis 0.01 mm inside the outer equator: a 0.63 mm chord.
    let roots = surface::torus_roots(
        Vec3::new(24.99, 0., -10.),
        Vec3::new(0., 0., 1.),
        Vec3::new(0., 0., 1.),
        20.,
        5.,
        [0., 20.],
    );
    let hits: Vec<f64> = roots
        .iter()
        .filter(|(_, grazing)| !grazing)
        .map(|(l, _)| *l)
        .collect();
    let half = (25f64 - det::powi(4.99f64, 2)).sqrt();
    assert!(
        hits.len() == 2
            && (hits[0] - (10. - half)).abs() < 1e-6
            && (hits[1] - (10. + half)).abs() < 1e-6,
        "{roots:?}"
    );
}

/// A frame at `o` with x along +X and y along +Y (z along +Z).
fn frame_at(o: [f64; 3]) -> k::Frame {
    k::Frame {
        origin: o,
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    }
}

/// A full circle about Z through vertex `v`.
fn circle(o: [f64; 3], r: f64, v: u32) -> Edge {
    Edge {
        vertices: [v, v],
        curve: Curve::CircleArc {
            frame: frame_at(o),
            radius: r,
            angle: [0., std::f64::consts::TAU],
        },
    }
}

fn uses(edge: u32, forward: bool) -> EdgeUse {
    EdgeUse { edge, forward }
}

/// A cylinder of radius `r` and height `h` standing on the XY plane, as analytic records.
fn cylinder(r: f64, h: f64) -> Brep {
    turned(r, r, h)
}

/// A cylinder whose circle edges run from `phase` through one full turn, so angle 0 lies
/// `phase` before the parameter end. The seam and the side face stay on `[0, TAU]`, as [`turned`].
fn cylinder_phased(r: f64, h: f64, phase: f64) -> Brep {
    let mut body = turned(r, r, h);
    let tau = std::f64::consts::TAU;
    for edge in &mut body.shells[0].edges {
        if let Curve::CircleArc { angle, .. } = &mut edge.curve {
            *angle = [phase, phase + tau];
        }
    }
    body
}

/// A cylinder (`r0 == r1`) or a cone frustum from radius `r0` at z = 0 to `r1` at z = `h`,
/// its seam at angle 0.
fn turned(r0: f64, r1: f64, h: f64) -> Brep {
    let tau = std::f64::consts::TAU;
    let seam = Edge {
        vertices: [0, 1],
        curve: Curve::Line {
            start: [r0, 0., 0.],
            end: [r1, 0., h],
        },
    };
    let edges = vec![circle([0.; 3], r0, 0), circle([0., 0., h], r1, 1), seam];
    let side = if r0 == r1 {
        Surface::Cylinder {
            frame: frame_at([0.; 3]),
            radius: r0,
            angle: [0., tau],
            height: [0., h],
        }
    } else {
        Surface::Cone {
            frame: frame_at([0.; 3]),
            radius_at_origin: r0,
            half_angle: det::atan((r1 - r0) / h),
            angle: [0., tau],
            height: [0., h],
        }
    };
    let faces = vec![
        Face {
            loops: vec![vec![
                uses(0, true),
                uses(2, true),
                uses(1, false),
                uses(2, false),
            ]],
            surface: side,
            forward: true,
        },
        Face {
            loops: vec![vec![uses(0, false)]],
            surface: Surface::Plane {
                origin: [0.; 3],
                u_axis: [1., 0., 0.],
                v_axis: [0., -1., 0.],
            },
            forward: true,
        },
        Face {
            loops: vec![vec![uses(1, true)]],
            surface: Surface::Plane {
                origin: [0., 0., h],
                u_axis: [1., 0., 0.],
                v_axis: [0., 1., 0.],
            },
            forward: true,
        },
    ];
    Brep {
        shells: vec![Shell {
            vertices: vec![[r0, 0., 0.], [r1, 0., h]],
            edges,
            faces,
        }],
    }
}

/// A sphere of radius `r` at the origin: two hemispheres meeting at the equator.
fn sphere(r: f64) -> Brep {
    let (tau, half) = (std::f64::consts::TAU, std::f64::consts::FRAC_PI_2);
    let hemisphere = |latitude: [f64; 2], forward| Face {
        loops: vec![vec![uses(0, forward)]],
        surface: Surface::Sphere {
            frame: frame_at([0.; 3]),
            radius: r,
            longitude: [0., tau],
            latitude,
        },
        forward: true,
    };
    let faces = vec![hemisphere([0., half], true), hemisphere([-half, 0.], false)];
    Brep {
        shells: vec![Shell {
            vertices: vec![[r, 0., 0.]],
            edges: vec![circle([0.; 3], r, 0)],
            faces,
        }],
    }
}

/// A torus about Z (major radius `big`, minor `small`): top and bottom halves meeting at the
/// outer and inner equators.
fn torus(big: f64, small: f64) -> Brep {
    let (tau, pi) = (std::f64::consts::TAU, std::f64::consts::PI);
    let half = |meridian: [f64; 2], forward: bool| Face {
        loops: vec![vec![uses(0, forward)], vec![uses(1, !forward)]],
        surface: Surface::Torus {
            frame: frame_at([0.; 3]),
            major_radius: big,
            minor_radius: small,
            longitude: [0., tau],
            meridian,
        },
        forward: true,
    };
    let edges = vec![
        circle([0.; 3], big + small, 0),
        circle([0.; 3], big - small, 1),
    ];
    let faces = vec![half([0., pi], true), half([pi, tau], false)];
    Brep {
        shells: vec![Shell {
            vertices: vec![[big + small, 0., 0.], [big - small, 0., 0.]],
            edges,
            faces,
        }],
    }
}

/// A bilinear (twisted) spline patch over x, y in [-5, 5] with z between 0 and 1.
fn twisted_patch() -> Brep {
    let p = [[-5., -5., 0.], [5., -5., 1.], [5., 5., 0.], [-5., 5., 1.]];
    let edges = (0..4)
        .map(|i| Edge {
            vertices: [i as u32, ((i + 1) % 4) as u32],
            curve: Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            },
        })
        .collect();
    let face = Face {
        loops: vec![(0..4).map(|e| uses(e, true)).collect()],
        surface: Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![vec![p[0], p[3]], vec![p[1], p[2]]],
        },
        forward: true,
    };
    Brep {
        shells: vec![Shell {
            vertices: p.to_vec(),
            edges,
            faces: vec![face],
        }],
    }
}

fn pieces(d: &Drawing) -> impl Iterator<Item = &Piece> {
    d.lines.iter().flat_map(|l| l.pieces.iter())
}

/// The turn of a circle edge's pieces drawn as exact conic arcs, or `None` when they are all
/// drawn as chords (weights too far apart to certify the circle): never a wrong exact arc.
fn turn_or_chords<'a>(pieces: impl Iterator<Item = &'a Piece>) -> Option<f64> {
    let pieces: Vec<&Piece> = pieces.collect();
    if pieces
        .iter()
        .all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. }))
    {
        return None;
    }
    let mut sweep = 0.;
    for p in pieces {
        assert_eq!(p.accuracy, CurveAccuracy::Analytic, "{p:?}");
        for g in &p.geometry {
            let Seg2::Conic { w, .. } = *g else {
                panic!("a circle is drawn as conic arcs: {g:?}")
            };
            sweep += 2. * det::acos(w);
        }
    }
    Some(sweep)
}

fn silhouette_pieces(d: &Drawing) -> Vec<&Piece> {
    d.lines
        .iter()
        .filter(|l| matches!(l.source, Source::Silhouette { .. }))
        .flat_map(|l| l.pieces.iter())
        .collect()
}

fn edge_line(d: &Drawing, placement: usize, edge: usize) -> &Line {
    let found = d.lines.iter().find(|l| {
        l.placement == placement && matches!(l.source, Source::Edge { edge: e, .. } if e == edge)
    });
    found.unwrap_or_else(|| panic!("no line for edge {edge} of placement {placement}"))
}

#[test]
fn nearest_points_on_a_traced_silhouette_are_found_as_by_every_chord() {
    use super::curve::C3;
    use super::silhouette::{closest_param, Closest};
    // A traced curve that winds back past itself, with repeated points (ties between chords)
    // and a zero-length chord.
    let mut pts: Vec<Vec3> = (0..700)
        .map(|i| {
            let t = f64::from(i) * 0.03;
            Vec3::new(10. * det::cos(t), 7. * det::sin(1.3 * t), 0.4 * t)
        })
        .collect();
    pts.insert(300, *pts.get(300).unwrap());
    let back: Vec<Vec3> = pts
        .iter()
        .rev()
        .take(50)
        .map(|p| *p + Vec3::new(0., 0., 1e-9))
        .collect();
    pts.extend(back);
    let c = C3::Polyline(pts);
    let closest = Closest::new(&c);
    let mut asked = 0;
    for i in 0..60 {
        for j in 0..60 {
            let p = Vec3::new(
                -14. + 0.47 * f64::from(i),
                -9. + 0.31 * f64::from(j),
                f64::from((i * 7 + j) % 23) * 0.4 - 1.,
            );
            assert_eq!(
                closest.param(p).map(f64::to_bits),
                closest_param(&c, p).map(f64::to_bits),
                "{p:?}"
            );
            asked += 1;
        }
    }
    assert_eq!(asked, 3600);
    // A point that is not finite, and a curve with one, are looked at chord by chord.
    let nan = Vec3::new(f64::NAN, 0., 0.);
    assert_eq!(
        closest.param(nan).map(f64::to_bits),
        closest_param(&c, nan).map(f64::to_bits)
    );
    let broken = C3::Polyline(vec![Vec3::ZERO, nan, Vec3::new(1., 0., 0.)]);
    let p = Vec3::new(0.5, 1., 0.);
    assert_eq!(
        Closest::new(&broken).param(p).map(f64::to_bits),
        closest_param(&broken, p).map(f64::to_bits)
    );
}

#[test]
fn a_cylinder_seen_from_the_side_has_exact_silhouette_lines() {
    let def = prepare(&cylinder(10., 30.), &Options::default()).unwrap();
    // Slightly from above, along +X (rulings at +-90 degrees) and along +Y (rulings at 0 and
    // 180 degrees: one runs along the seam, which is not drawn as an edge).
    for dir in [Vec3::new(1., 0., -0.3), Vec3::new(0., 1., -0.3)] {
        let view = View::new(dir, Vec3::new(0., 0., 1.)).unwrap();
        let d = hidden_lines(
            std::slice::from_ref(&def),
            &[identity(0, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        check_cylinder_sides(&d, &view);
    }
}

fn check_cylinder_sides(d: &Drawing, view: &View) {
    let sil = silhouette_pieces(d);
    assert!(!sil.is_empty());
    let rise = 30. * view.y.z;
    let mut sides = Vec::new();
    for p in sil {
        assert_eq!(p.accuracy, CurveAccuracy::Analytic);
        assert_eq!(p.visibility, Visibility::Visible);
        for g in &p.geometry {
            let Seg2::Line { a, b } = *g else {
                panic!("a silhouette ruling is a line: {g:?}")
            };
            assert!(
                (a.x.abs() - 10.).abs() < 1e-12 && (a.x - b.x).abs() < 1e-12,
                "{g:?}"
            );
            sides.push((a.x.signum(), (b.y - a.y).abs()));
        }
    }
    for side in [-1., 1.] {
        let len: f64 = sides.iter().filter(|s| s.0 == side).map(|s| s.1).sum();
        assert!((len - rise).abs() < 1e-9, "side {side}: {len} vs {rise}");
    }
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
    assert!(d.unsupported.is_empty());
}

/// The largest distance among the ends and the middle of every segment: a folded conic whose
/// chord is short, and a line whose ends have collapsed, both count as the stroke drawn.
fn screen_extent(piece: &Piece) -> f64 {
    let mut pts = Vec::new();
    for g in &piece.geometry {
        for t in [0., 0.5, 1.] {
            pts.push(g.point_at(t));
        }
    }
    let mut extent = 0_f64;
    for i in 0..pts.len() {
        for j in (i + 1)..pts.len() {
            let d = pts[i].dist(pts[j]);
            if d.is_finite() {
                extent = extent.max(d);
            }
        }
    }
    extent
}

#[test]
fn an_edge_on_circle_whose_seam_is_just_off_the_fold_has_no_sub_nanometre_piece() {
    // Parameter is the circle angle. Seen along -Y with up +Z, screen x is -X, so the
    // projection of a circle about Z turns back at angle 0 (screen x = -R) and at angle π
    // (screen x = +R). The circles run [phase, phase + TAU], so angle 0 is parameter TAU,
    // `phase` before the end.
    // Off that fold the screen moves R * (1 - cos dt) = R * dt^2 / 2. For R = 10 and
    // dt = phase = 4e-8 that is 8e-15 mm, under a nanometre (1e-6 mm). The 3D chord is
    // R * phase = 4e-7 mm. A cut is merged only when its parameter gap is at most 1e-10 of
    // a full turn (about 6.3e-10) and its 3D gap is at most 1e-9 of the scene diagonal.
    // The cylinder's box is 20 by 20 by 30, so that diagonal is sqrt(1700) (about 41.2)
    // and the 3D limit is about 4.1e-8 mm. The parameter gap alone is already larger, and
    // the chord is still above the 3D limit. The tail past the fold is not the visibility
    // of the piece before it, so it stays.
    let (r, h, phase) = (10., 30., 4e-8);
    let opts = Options {
        threads: 1,
        ..Options::default()
    };
    let view = View::new(Vec3::new(0., -1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let def = prepare(&cylinder_phased(r, h, phase), &opts).unwrap();
    let d = hidden_lines(
        std::slice::from_ref(&def),
        &[identity(0, [0.; 3])],
        &view,
        &opts,
        &never,
    )
    .unwrap();
    for (edge, z) in [(0, 0.), (1, h)] {
        let line = edge_line(&d, 0, edge);
        for (i, piece) in line.pieces.iter().enumerate() {
            let extent = screen_extent(piece);
            assert!(
                extent >= 1e-6,
                "edge {edge} piece {i} t=[{:.6e}, {:.6e}] vis={:?} covered={} extent={extent:.6e}",
                piece.t[0],
                piece.t[1],
                piece.visibility,
                piece.covered,
            );
        }
        for side in [r, -r] {
            let target = Vec2::new(side, z);
            let mut best = f64::MAX;
            for piece in &line.pieces {
                for g in &piece.geometry {
                    for t in [0., 0.5, 1.] {
                        let dist = g.point_at(t).dist(target);
                        if dist.is_finite() {
                            best = best.min(dist);
                        }
                    }
                }
            }
            assert!(
                best < 1e-6,
                "edge {edge} misses screen ({side}, {z}) by {best}"
            );
        }
        let drawn: f64 = line
            .pieces
            .iter()
            .map(screen_extent)
            .filter(|extent| *extent >= 1e-6)
            .sum();
        assert!(
            drawn >= 2. * r - 1e-4,
            "edge {edge} draws {drawn} mm of a {r} mm radius"
        );
    }
}

#[test]
fn a_cylinder_one_twentieth_of_a_millimetre_tall_keeps_its_silhouette_lines() {
    // A real edge of this height must not be dropped with the sub-nanometre tail above.
    let opts = Options {
        threads: 1,
        ..Options::default()
    };
    let view = View::new(Vec3::new(0., -1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let def = prepare(&cylinder(10., 0.05), &opts).unwrap();
    let d = hidden_lines(
        std::slice::from_ref(&def),
        &[identity(0, [0.; 3])],
        &view,
        &opts,
        &never,
    )
    .unwrap();
    let sil = silhouette_pieces(&d);
    assert!(!sil.is_empty());
    let mut sides = Vec::new();
    for p in sil {
        assert_eq!(p.accuracy, CurveAccuracy::Analytic);
        assert_eq!(p.visibility, Visibility::Visible);
        for g in &p.geometry {
            let Seg2::Line { a, b } = *g else {
                panic!("a silhouette ruling is a line: {g:?}")
            };
            assert!(
                (a.x.abs() - 10.).abs() < 1e-12 && (a.x - b.x).abs() < 1e-12,
                "{g:?}"
            );
            sides.push((a.x.signum(), (b.y - a.y).abs()));
        }
    }
    for side in [-1., 1.] {
        let len: f64 = sides.iter().filter(|s| s.0 == side).map(|s| s.1).sum();
        assert!((len - 0.05).abs() < 1e-6, "side {side}: {len} vs 0.05");
    }
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
    assert!(d.unsupported.is_empty());
}

#[test]
fn a_sphere_outline_is_exact_conic_arcs_in_any_view() {
    let def = prepare(&sphere(10.), &Options::default()).unwrap();
    let views = [
        (Vec3::new(1., 2., 3.), Vec3::new(0., 0., 1.)),
        (Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)),
        (Vec3::new(-0.3, 1., 0.1), Vec3::new(0., 0., 1.)),
    ];
    for (dir, up) in views {
        let view = View::new(dir, up).unwrap();
        let d = hidden_lines(
            std::slice::from_ref(&def),
            &[identity(0, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        // The outline: every uncovered visible piece lies on the circle of radius 10.
        let mut drawn = 0.;
        for p in pieces(&d).filter(|p| {
            p.visibility == Visibility::Visible
                && !p.covered
                && p.geometry.iter().all(|g| matches!(g, Seg2::Conic { .. }))
        }) {
            assert_eq!(p.accuracy, CurveAccuracy::Analytic);
            for g in &p.geometry {
                let ends = (g.point_at(0.), g.point_at(1.));
                if (ends.0.len() - 10.).abs() > 1e-9 {
                    continue;
                }
                for k in 0..=16 {
                    let q = g.point_at(k as f64 / 16.);
                    assert!(
                        (q.len() - 10.).abs() < 1e-9,
                        "{dir:?}: {q:?} off the outline"
                    );
                }
                drawn += ends.0.dist(ends.1);
            }
        }
        assert!(
            drawn > 40.,
            "{dir:?}: the outline is drawn ({drawn} mm of chords)"
        );
        for p in silhouette_pieces(&d) {
            assert!(
                p.geometry.iter().all(|g| matches!(g, Seg2::Conic { .. })),
                "{dir:?}: {p:?}"
            );
        }
        assert_eq!(d.stats.uncertain_uncovered, 0, "{dir:?}: {:?}", d.stats);
    }
}

#[test]
fn a_torus_seen_face_on_is_drawn_at_both_equators() {
    let def = prepare(&torus(20., 5.), &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let (mut outer, mut inner) = (false, false);
    for p in pieces(&d).filter(|p| p.visibility == Visibility::Visible && !p.covered) {
        for g in &p.geometry {
            for k in 0..=8 {
                let r = g.point_at(k as f64 / 8.).len();
                assert!(
                    (r - 25.).abs() < 1e-9 || (r - 15.).abs() < 1e-9,
                    "a point at radius {r}"
                );
                outer |= (r - 25.).abs() < 1e-9;
                inner |= (r - 15.).abs() < 1e-9;
            }
        }
    }
    assert!(outer && inner);
    // Both equators are silhouettes along the seams between the halves: one curve each.
    assert_eq!(d.stats.silhouettes, 2, "{:?}", d.stats);
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
}

/// `body` (one of [`turned`]) with its side on a torus stored as the spline a full revolve makes:
/// ring radius `ring`, tube radius `tube`, the tube's centre at height `centre`, between the tube
/// angles `low` and `top`. The body's two circles must lie at those angles.
fn with_round_side(
    mut body: Brep,
    [ring, tube]: [f64; 2],
    centre: f64,
    [low, top]: [f64; 2],
) -> Brep {
    let shell = &mut body.shells[0];
    shell.edges[2].curve = Curve::CircleArc {
        frame: k::Frame {
            origin: [ring, 0., centre],
            x_axis: [1., 0., 0.],
            y_axis: [0., 0., 1.],
        },
        radius: tube,
        angle: [low, top],
    };
    // The meridian as one rational quadratic span, turned as four quarter turns.
    let (mid, half) = (0.5 * (low + top), 0.5 * (top - low));
    let meridian = [
        (low, tube, 1.),
        (mid, tube / det::cos(half), det::cos(half)),
        (top, tube, 1.),
    ];
    let homogeneous = (0..9)
        .map(|i| {
            let turn = f64::from(i) * std::f64::consts::FRAC_PI_4;
            let wi = if i % 2 == 0 {
                1.
            } else {
                std::f64::consts::FRAC_1_SQRT_2
            };
            meridian
                .iter()
                .map(|&(s, r, wj)| {
                    let (rho, w) = (ring + r * det::cos(s), wi * wj);
                    [
                        rho * det::cos(turn) * wj,
                        rho * det::sin(turn) * wj,
                        (centre + r * det::sin(s)) * w,
                        w,
                    ]
                })
                .collect()
        })
        .collect();
    shell.faces[0].surface = Surface::RationalSpline {
        u_knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        v_knots: vec![0., 0., 0., 1., 1., 1.],
        homogeneous,
    };
    body
}

/// A part turned about Z whose round side is a face of a torus stored as the spline a full revolve
/// makes: ring radius `ring`, tube radius 9.6, the tube's centre 2.8 below the flat top. The side
/// runs from the top down to a flat bottom 6 below it, or to the axis when `closed`. Its lowest and
/// highest tube angles come with it.
fn dome(ring: f64, closed: bool) -> (Brep, [f64; 2]) {
    let tube = 9.6;
    let out = |drop: f64| (tube * tube - drop * drop).sqrt();
    // The tube meets the axis where its distance from it, ring - sqrt(tube^2 - drop^2), is 0.
    let (drop, across) = if closed {
        (out(ring), -ring)
    } else {
        (8.8, out(8.8))
    };
    let (top, low) = (det::atan2(-2.8, out(2.8)), det::atan2(-drop, across));
    let height = drop - 2.8;
    let body = turned(ring + across, ring + out(2.8), height);
    let mut body = with_round_side(body, [ring, tube], drop, [low, top]);
    if closed {
        // The side ends in a point: no bottom edge and no bottom face.
        let shell = &mut body.shells[0];
        shell.vertices[0] = [0.; 3];
        shell.faces.remove(1);
        shell.faces[0].loops = vec![vec![uses(1, true), uses(0, false), uses(1, false)]];
        shell.faces[1].loops = vec![vec![uses(0, true)]];
        shell.edges.remove(0);
        shell.edges[0].vertices = [1, 1];
    }
    (body, [low, top])
}

/// A torus face's outline is the part of the tube's circle inside the face, however small the ring
/// (#38159). With the ring smaller than the tube, the circle crosses the axis and comes back
/// 2 ring cos(s) inside itself. Seen from the front the outline is the side's own arc to the left
/// and to the right: as tall as the part, 9.6 (top - low) long on each side, and as wide as the
/// top edge, 2 (ring + sqrt(9.6^2 - 2.8^2)). The whole circle would be 19.2 tall.
/// A side that runs down to the axis turns up again before it gets there: it is level all round the
/// circle of radius `ring` at tube angle -90 degrees, an outline too, seen edge on as a level line,
/// and its outline is 9.6 - 2.8 tall, down to that circle.
#[test]
fn a_torus_face_with_a_small_ring_draws_only_its_own_part_of_the_circle() {
    let rings = [0., 0.001, 0.0174, 0.05, 0.1, 0.2, 0.5, 1., 5., 12.];
    let open = rings.map(|ring| (ring, false));
    // Down to the axis: only a tube that reaches it.
    let closed = [0.001, 0.0174, 0.2, 0.5, 5.].map(|ring| (ring, true));
    for (ring, closed) in open.into_iter().chain(closed) {
        let (body, [low, top]) = dome(ring, closed);
        let height = if closed { 9.6 - 2.8 } else { 6. };
        let def = prepare(&body, &Options::default()).unwrap();
        let kind = if ring == 0. { "sphere" } else { "torus" };
        assert_eq!(
            def.report.surfaces.get(kind),
            Some(&1),
            "ring {ring}: {:?}",
            def.report
        );
        let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
        let d = hidden_lines(
            &[def],
            &[identity(0, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        assert!(d.unsupported.is_empty(), "ring {ring}: {:?}", d.unsupported);
        let (mut lo, mut hi, mut length) = ([f64::MAX; 2], [f64::MIN; 2], 0.);
        for g in silhouette_pieces(&d).iter().flat_map(|p| &p.geometry) {
            let points: Vec<_> = (0..=64).map(|k| g.point_at(k as f64 / 64.)).collect();
            for p in &points {
                lo = [lo[0].min(p.x), lo[1].min(p.y)];
                hi = [hi[0].max(p.x), hi[1].max(p.y)];
            }
            // A level line is that lowest circle, not the tube's.
            if points.iter().any(|p| (p.y - points[0].y).abs() > 1e-9) {
                length += points.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
            }
        }
        // The outline may run on past an edge by the chords the edge is sampled in: under 1e-3.
        let wide = 2. * (ring + (9.6f64 * 9.6 - 2.8 * 2.8).sqrt());
        let long = 2. * 9.6 * (top - low);
        assert!(
            (hi[1] - lo[1] - height).abs() < 1e-3
                && (hi[0] - lo[0] - wide).abs() < 1e-3
                && (length - long).abs() < 5e-3,
            "ring {ring}, closed {closed}: {} tall for {height}, {} wide for {wide}, {length} long for {long}",
            hi[1] - lo[1],
            hi[0] - lo[0],
        );
    }
}

/// A round side that runs a little past its own highest circle dips behind it: seen from the front
/// that last piece of the outline is hidden, however shallow the dip. The ring is 6 and the tube
/// 11.999, so the highest circle has radius 6 and lies 11.999 above the tube's centre. The side
/// starts on a flat bottom 0.689 above the centre and ends on a flat floor of the given radius
/// inside that circle. In front view, at a distance x < 6 from the axis, the ray to the viewer
/// starts in the side and leaves it at the distance 12 - x, on the circle's other side: hidden.
/// What is seen is the same for every dip:
/// - the tube's circle on both sides from the bottom to its top, at tube angles from
///   low = asin(0.689 / 11.999) = 0.0574531 to pi / 2 = 1.5707963: 2 x 11.999 x 1.5133433 =
///   36.317212;
/// - the highest circle, edge on: 2 x 6 = 12;
/// - the bottom's edge, edge on: 2 (6 + sqrt(11.999^2 - 0.689^2)) = 2 x 17.979202 = 35.958404.
///
/// Together 84.275616. The floor's radius r puts the inner end asin((6 - r) / 11.999) past the top:
/// - 4.7602: 0.103510 past it, 0.064 deep. Drawn, its two sides would add 2.484;
/// - 5.6536: 0.028873 past it, 0.005 deep. They would add 0.693;
/// - 2: 0.339866 past it, 0.686 deep, more than a tenth of the whole side.
#[test]
fn a_round_side_that_dips_past_its_highest_circle_hides_the_dip() {
    let (ring, tube, foot) = (6., 11.999, 0.689);
    let low = det::asin(foot / tube);
    for floor in [4.7602, 5.6536, 2.] {
        let past = det::asin((ring - floor) / tube);
        let top = std::f64::consts::FRAC_PI_2 + past;
        let body = turned(
            ring + tube * det::cos(low),
            floor,
            tube * det::cos(past) - foot,
        );
        let body = with_round_side(body, [ring, tube], -foot, [low, top]);
        let def = prepare(&body, &Options::default()).unwrap();
        assert_eq!(
            def.report.surfaces.get("torus"),
            Some(&1),
            "floor {floor}: {:?}",
            def.report
        );
        let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
        let d = hidden_lines(
            &[def],
            &[identity(0, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        assert!(
            d.unsupported.is_empty(),
            "floor {floor}: {:?}",
            d.unsupported
        );
        let drawn: f64 = d
            .lines
            .iter()
            .flat_map(|l| &l.pieces)
            .filter(|p| p.visibility != Visibility::Hidden && !p.covered)
            .flat_map(|p| &p.geometry)
            .map(|g| {
                let points: Vec<_> = (0..=64).map(|k| g.point_at(k as f64 / 64.)).collect();
                points.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()
            })
            .sum();
        // 64 chords are shorter than their arc of 1.513 by 1.513^2 / (24 x 64^2) of it: 0.0009.
        assert!(
            (drawn - 84.275_616).abs() < 5e-3,
            "floor {floor}: {drawn} long for 84.275616"
        );
    }
}

#[test]
fn an_edge_under_a_torus_is_hidden_where_the_tube_covers_it() {
    // Looking down on a torus (R 20, r 5) over a long bar: the bar's top edge along y = 1 is
    // hidden where sqrt(x^2 + 1) is between 15 and 25.
    let t = prepare(&torus(20., 5.), &Options::default()).unwrap();
    let bar = prepare(
        &cuboid([-40., -1., -12.], [40., 1., -10.]),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[t, bar],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    // Edge 3 joins corners 6 (-40, 1, -10) and 7 (40, 1, -10): x = 80 t - 40.
    let hidden: Vec<[f64; 2]> = edge_line(&d, 1, 3)
        .pieces
        .iter()
        .filter(|p| p.visibility == Visibility::Hidden)
        .map(|p| [p.t[0] * 80. - 40., p.t[1] * 80. - 40.])
        .collect();
    let (a, b) = (224f64.sqrt(), 624f64.sqrt());
    assert_eq!(hidden.len(), 2, "{hidden:?}");
    for (h, want) in hidden.iter().zip([[-b, -a], [a, b]]) {
        assert!(
            (h[0] - want[0]).abs() < 1e-9 && (h[1] - want[1]).abs() < 1e-9,
            "{hidden:?}"
        );
    }
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
}

#[test]
fn a_part_far_from_the_origin_draws_the_same_as_at_the_origin() {
    let def = prepare(&cylinder(10., 30.), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -0.7, -0.4), Vec3::new(0., 0., 1.)).unwrap();
    let defs = [def];
    let states = |d: &Drawing| -> Vec<(Visibility, bool, usize)> {
        pieces(d)
            .map(|p| (p.visibility, p.covered, p.geometry.len()))
            .collect()
    };
    let base = hidden_lines(
        &defs,
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for t in [[1e5, 2e5, -3e5], [1e7, 2e7, -3e7]] {
        let d = hidden_lines(&defs, &[identity(0, t)], &view, &Options::default(), &never).unwrap();
        assert_eq!(states(&base), states(&d), "classification moved at {t:?}");
        let shift = view.screen(Vec3::new(t[0], t[1], t[2]));
        // Only the final shift back to the caller's frame rounds: about 1e-16 of |t|.
        let tol = 1e-15 * (t[0].abs() + t[1].abs() + t[2].abs()) + 1e-9;
        for (a, b) in pieces(&base).zip(pieces(&d)) {
            for (g, h) in a.geometry.iter().zip(&b.geometry) {
                for s in [0., 0.5, 1.] {
                    let (p, q) = (g.point_at(s), h.point_at(s));
                    assert!(
                        (q.x - shift[0] - p.x).abs() < tol && (q.y - shift[1] - p.y).abs() < tol,
                        "{p:?} vs {q:?} at {t:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn freeform_faces_are_reported_and_never_hide_for_certain() {
    let patch = prepare(&twisted_patch(), &Options::default()).unwrap();
    assert_eq!(patch.report.freeform_faces, vec![0]);
    // A bar under the patch, seen from above: its top edges (2, 3, 6, 7) are behind the patch only.
    let bar = prepare(&cuboid([-2., -1., -5.], [2., 1., -3.]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(0.1, 0.05, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [patch, bar];
    let scene = [identity(0, [0.; 3]), identity(1, [0.; 3])];
    let top = |d: &Drawing| -> Vec<Visibility> {
        [2, 3, 6, 7]
            .iter()
            .flat_map(|&e| edge_line(d, 1, e).pieces.iter().map(|p| p.visibility))
            .collect::<Vec<_>>()
    };
    let d = hidden_lines(&defs, &scene, &view, &Options::default(), &never).unwrap();
    assert_eq!(
        d.unsupported,
        vec![Unsupported {
            placement: 0,
            face: 0,
            reason: "freeform face"
        }]
    );
    assert!(
        top(&d).iter().all(|v| *v == Visibility::Uncertain),
        "{:?}",
        top(&d)
    );
    // With freeform faces handled the patch hides them.
    let d = hidden_lines(
        &defs,
        &scene,
        &view,
        &Options {
            freeform: true,
            ..Options::default()
        },
        &never,
    )
    .unwrap();
    assert!(d.unsupported.is_empty());
    assert!(
        top(&d).iter().all(|v| *v == Visibility::Hidden),
        "{:?}",
        top(&d)
    );
}

#[test]
fn a_flat_spline_patch_is_a_plane_that_hides_for_certain() {
    // A bilinear patch with all four corners at z = 0 over a bar whose top is at z = -1.
    let p = [[-5., -5., 0.], [5., -5., 0.], [5., 5., 0.], [-5., 5., 0.]];
    let edges = (0..4)
        .map(|i| Edge {
            vertices: [i as u32, ((i + 1) % 4) as u32],
            curve: Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            },
        })
        .collect();
    let face = Face {
        loops: vec![(0..4).map(|e| uses(e, true)).collect()],
        surface: Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![vec![p[0], p[3]], vec![p[1], p[2]]],
        },
        forward: true,
    };
    let patch = prepare(
        &Brep {
            shells: vec![Shell {
                vertices: p.to_vec(),
                edges,
                faces: vec![face],
            }],
        },
        &Options::default(),
    )
    .unwrap();
    assert!(patch.report.freeform_faces.is_empty());
    let bar = prepare(&cuboid([-2., -1., -3.], [2., 1., -1.]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(0.1, 0.05, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[patch, bar],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(d.unsupported.is_empty());
    let top: Vec<Visibility> = [2, 3, 6, 7]
        .iter()
        .flat_map(|&e| edge_line(&d, 1, e).pieces.iter().map(|p| p.visibility))
        .collect();
    assert!(top.iter().all(|v| *v == Visibility::Hidden), "{top:?}");
}

/// The Bernstein coefficients of the product of two polynomials given by theirs.
fn bernstein_product(a: &[f64], b: &[f64]) -> Vec<f64> {
    let binom =
        |n: usize, k: usize| (0..k).fold(1f64, |acc, i| acc * (n - i) as f64 / (i + 1) as f64);
    let (m, n) = (a.len() - 1, b.len() - 1);
    (0..=m + n)
        .map(|k| {
            let terms = (k.saturating_sub(n)..=k.min(m))
                .map(|i| binom(m, i) * binom(n, k - i) * a[i] * b[k - i]);
            terms.sum::<f64>() / binom(m + n, k)
        })
        .collect()
}

#[test]
fn a_circle_racing_through_its_first_turn_is_drawn_whole_edge_on() {
    // A closed rational sextic on the circle of radius 10: 10 (A + iB)^6 / |A + iB|^6 with
    // A = 0.05 + 0.95 t, B = sqrt 3 t. It turns 3.6 rad in its first screen sample step, and
    // seen along its plane that step looks straight; the arcs must still turn 360 degrees.
    // A + iB = 0.05 (1 - t) + (1 + i sqrt 3) t, so (A + iB)^6 has the Bernstein coefficients
    // 0.05^(6-k) (1 + i sqrt 3)^k, and A^2 + B^2 the coefficients 0.0025, 0.05, 4.
    let c1 = (1f64, 3f64.sqrt());
    let mut num = Vec::new();
    let mut pw = (1f64, 0f64);
    for k in 0..=6 {
        num.push((
            det::powi(0.05f64, 6 - k) * pw.0,
            det::powi(0.05f64, 6 - k) * pw.1,
        ));
        pw = (pw.0 * c1.0 - pw.1 * c1.1, pw.0 * c1.1 + pw.1 * c1.0);
    }
    let q = [0.0025, 0.05, 4.];
    let w = bernstein_product(&bernstein_product(&q, &q), &q);
    let homogeneous: Vec<[f64; 4]> = num
        .iter()
        .zip(&w)
        .map(|((re, im), w)| [10. * re, 10. * im, 0., *w])
        .collect();
    let start = [10., 0., 0.];
    let disc = Brep {
        shells: vec![Shell {
            vertices: vec![start],
            edges: vec![Edge {
                vertices: [0, 0],
                curve: Curve::RationalSpline {
                    knots: [[0.; 7], [1.; 7]].concat(),
                    homogeneous,
                },
            }],
            faces: vec![Face {
                loops: vec![vec![uses(0, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&disc, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    if let Some(sweep) = turn_or_chords(pieces(&d)) {
        assert!(
            (sweep - std::f64::consts::TAU).abs() < 1e-9,
            "the arcs turn {sweep} rad"
        );
    }
}

#[test]
fn an_arc_racing_through_almost_a_full_turn_is_drawn_whole() {
    // 10 z^4 / |z|^4 with z = (1 - t) + 400 e^(i (pi/2 - 0.01)) t: an exact arc of radius 10 that
    // turns 2 pi - 0.04 almost all within t < 0.01, closed by a short line. Seen along its plane
    // at -0.45 rad, the first samples look straight and turn little between them; the arcs
    // must still turn the whole 2 pi - 0.04.
    let phi = std::f64::consts::FRAC_PI_2 - 0.01;
    let c1 = (400. * det::cos(phi), 400. * det::sin(phi));
    let mut num = Vec::new();
    let mut pw = (1f64, 0f64);
    for _ in 0..=4 {
        num.push(pw);
        pw = (pw.0 * c1.0 - pw.1 * c1.1, pw.0 * c1.1 + pw.1 * c1.0);
    }
    let q = [1., c1.0, 160_000.];
    let w = bernstein_product(&q, &q);
    let homogeneous: Vec<[f64; 4]> = num
        .iter()
        .zip(&w)
        .map(|((re, im), w)| [10. * re, 10. * im, 0., *w])
        .collect();
    let sweep_want = 4. * phi;
    let end = [10. * det::cos(sweep_want), 10. * det::sin(sweep_want), 0.];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![[10., 0., 0.], end],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::RationalSpline {
                        knots: [[0.; 5], [1.; 5]].concat(),
                        homogeneous,
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: end,
                        end: [10., 0., 0.],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&shape, &Options::default()).unwrap();
    let view = View::new(
        Vec3::new(det::sin(0.45f64), det::cos(0.45f64), 0.),
        Vec3::new(0., 0., 1.),
    )
    .unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    if let Some(sweep) = turn_or_chords(edge_line(&d, 0, 0).pieces.iter()) {
        assert!(
            (sweep - sweep_want).abs() < 1e-9,
            "the arcs turn {sweep} rad, want {sweep_want}"
        );
    }
}

#[test]
fn a_short_piece_of_a_fast_arc_turns_its_own_way() {
    // An exact arc of radius 10 as a quartic rational spline of two spans: 0 to 5 rad over the
    // parameters 0 to 1e-6, then on to 5.8 rad; a chord closes the loop. A box in front, seen
    // along -Z, cuts the arc into pieces a fraction of 1e-6 long that turn several radians.
    let span = |c0: (f64, f64), c1: (f64, f64)| -> Vec<[f64; 4]> {
        let mul = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
        let pw = |c: (f64, f64), k: usize| (0..k).fold((1., 0.), |acc, _| mul(acc, c));
        let q = [
            c0.0 * c0.0 + c0.1 * c0.1,
            c0.0 * c1.0 + c0.1 * c1.1,
            c1.0 * c1.0 + c1.1 * c1.1,
        ];
        let w = bernstein_product(&q, &q);
        (0..=4)
            .map(|k| {
                let z = mul(pw(c0, 4 - k), pw(c1, k));
                [10. * z.0, 10. * z.1, 0., w[k]]
            })
            .collect()
    };
    let unit = |a: f64| (det::cos(a), det::sin(a));
    // Weights far apart in the first span (|z| from 1 to 40) crowd its turn near its start.
    let fast = (40. * det::cos(1.25f64), 40. * det::sin(1.25f64));
    let first = span(unit(0.), fast);
    let second = span(fast, unit(1.45));
    let homogeneous: Vec<[f64; 4]> = first.iter().chain(second.iter().skip(1)).copied().collect();
    let end = [10. * det::cos(5.8f64), 10. * det::sin(5.8f64), 0.];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![[10., 0., 0.], end],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::RationalSpline {
                        knots: [vec![0.; 5], vec![1e-6; 4], vec![1.; 5]].concat(),
                        homogeneous,
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: end,
                        end: [10., 0., 0.],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let arc = prepare(&shape, &Options::default()).unwrap();
    let block = prepare(
        &cuboid([-8.2, -11., 1.], [11., -0.001, 2.]),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[arc, block],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let line = edge_line(&d, 0, 0);
    assert!(line.pieces.len() > 1, "the block splits the arc");
    if let Some(sweep) = turn_or_chords(line.pieces.iter()) {
        assert!(
            (sweep - 5.8).abs() < 1e-9,
            "the pieces turn {sweep} rad in all, want 5.8"
        );
    }
}

/// The homogeneous control points of an exact quartic arc of radius 10 about the origin from
/// angle `a0` to `a1` (z^4 / |z|^4 with z running straight between the quarter angles).
fn quartic_arc(a0: f64, a1: f64) -> Vec<[f64; 4]> {
    let (c0, c1) = (det::cos(a0 / 4.), det::sin(a0 / 4.));
    let (d0, d1) = (det::cos(a1 / 4.), det::sin(a1 / 4.));
    let mul = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let pw = |c: (f64, f64), k: usize| (0..k).fold((1., 0.), |acc, _| mul(acc, c));
    let q = [1., c0 * d0 + c1 * d1, 1.];
    let w = bernstein_product(&q, &q);
    (0..=4)
        .map(|k| {
            let z = mul(pw((c0, c1), 4 - k), pw((d0, d1), k));
            [10. * z.0, 10. * z.1, 0., w[k]]
        })
        .collect()
}

#[test]
fn an_arc_whose_whole_domain_is_8_roundings_wide_is_not_guessed() {
    // An exact arc of radius 10 turning +3.75 rad over the parameters 0.25 to 0.25 + 2^-51
    // (8 roundings), closed by a chord: drawn as the right arc or as chords, never as the short
    // arc the other way round, through (0, -10).
    let k = 0.25 + det::powi(2f64, -51);
    let end = [10. * det::cos(3.75f64), 10. * det::sin(3.75f64), 0.];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![[10., 0., 0.], end],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::RationalSpline {
                        knots: [vec![0.25; 5], vec![k; 5]].concat(),
                        homogeneous: quartic_arc(0., 3.75),
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: end,
                        end: [10., 0., 0.],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&shape, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    if let Some(sweep) = turn_or_chords(edge_line(&d, 0, 0).pieces.iter()) {
        assert!((sweep - 3.75).abs() < 1e-9, "the arcs turn {sweep} rad");
    }
    for p in &edge_line(&d, 0, 0).pieces {
        for g in &p.geometry {
            for s in [0., 0.25, 0.5, 0.75, 1.] {
                assert!(
                    g.point_at(s).dist(Vec2::new(0., -10.)) > 1.,
                    "{g:?} passes the wrong side"
                );
            }
        }
    }
}

#[test]
fn a_piece_in_a_knot_span_of_1e_11_turns_its_own_way() {
    // An exact arc of radius 10 in three quartic spans: 0 to 0.1 rad, then 0.1 to 3.85 rad over
    // the parameters 0.25 to 0.25 + 1e-11, then on to 4.5 rad. Two blocks in front hide the
    // outer spans, so the middle one is a visible piece of its own turning 3.75 rad.
    let span = quartic_arc;
    let (s1, s2, s3) = (span(0., 0.1), span(0.1, 3.85), span(3.85, 4.5));
    let homogeneous: Vec<[f64; 4]> = s1
        .iter()
        .chain(s2.iter().skip(1))
        .chain(s3.iter().skip(1))
        .copied()
        .collect();
    let k = 0.25 + 1e-11;
    let end = [10. * det::cos(4.5f64), 10. * det::sin(4.5f64), 0.];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![[10., 0., 0.], end],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::RationalSpline {
                        knots: [vec![0.; 5], vec![0.25; 4], vec![k; 4], vec![1.; 5]].concat(),
                        homogeneous,
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: end,
                        end: [10., 0., 0.],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let arc = prepare(&shape, &Options::default()).unwrap();
    let low = prepare(
        &cuboid([9., -1., 1.], [11., 10. * det::sin(0.1f64), 2.]),
        &Options::default(),
    )
    .unwrap();
    let high = prepare(
        &cuboid([-11., -11., 1.], [0., 10. * det::sin(3.85f64), 2.]),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let scene = [
        identity(0, [0.; 3]),
        identity(1, [0.; 3]),
        identity(2, [0.; 3]),
    ];
    let d = hidden_lines(
        &[arc, low, high],
        &scene,
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let line = edge_line(&d, 0, 0);
    let mut sweep = 0.;
    for p in &line.pieces {
        for g in &p.geometry {
            match *g {
                Seg2::Conic { w, .. } => sweep += 2. * det::acos(w),
                _ => panic!("an arc is drawn as conic arcs: {g:?}"),
            }
        }
    }
    assert!(
        line.pieces.len() >= 3,
        "{:?}",
        line.pieces.iter().map(|p| p.t).collect::<Vec<_>>()
    );
    assert!(
        (sweep - 4.5).abs() < 1e-9,
        "the pieces turn {sweep} rad in all, want 4.5"
    );
}

#[test]
fn a_curve_that_swerves_where_its_weight_is_near_zero_is_not_taken_for_a_circle() {
    // 1e-12 (1 - t)^3 (0, -10) + t Q(t), Q the exact quarter circle of radius 10 from (10, 0)
    // to (0, 10): on the circle at every check point to 1.3e-9 mm, yet near t = 1e-12, where
    // its weight is tiny, it passes (5, -5), 2.9 mm inside. Drawn as chords, not an arc.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let q = [
        [10., 0., 0., 1.],
        [10. * s, 10. * s, 0., s],
        [0., 10., 0., 1.],
    ];
    let homogeneous: Vec<[f64; 4]> = (0..4)
        .map(|k| {
            let tq: Vec<f64> = (0..4)
                .map(|c| bernstein_product(&[0., 1.], &q.map(|h| h[c]))[k])
                .collect();
            let a = if k == 0 {
                [0., -10e-12, 0., 1e-12]
            } else {
                [0.; 4]
            };
            [tq[0] + a[0], tq[1] + a[1], tq[2] + a[2], tq[3] + a[3]]
        })
        .collect();
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![[0., -10., 0.], [0., 10., 0.]],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::RationalSpline {
                        knots: [[0.; 4], [1.; 4]].concat(),
                        homogeneous,
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: [0., 10., 0.],
                        end: [0., -10., 0.],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&shape, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(
        edge_line(&d, 0, 0)
            .pieces
            .iter()
            .all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })),
        "{d:?}"
    );
}

#[test]
fn an_edge_leaving_a_left_out_faces_box_in_front_stays_visible() {
    // Over the twisted patch (x, y in [-5, 5], z in [0, 1]), seen from above, an edge from
    // (-10, 0, -1) up to (0, 0, 5): below the patch's level only outside its box, inside the
    // box above the patch. Nothing can hide it.
    let patch = prepare(&twisted_patch(), &Options::default()).unwrap();
    let c = [
        [-10., 0., -1.],
        [0., 0., 5.],
        [0., 0.2, 5.],
        [-10., 0.2, -1.],
    ];
    let edges = (0..4)
        .map(|i| Edge {
            vertices: [i as u32, ((i + 1) % 4) as u32],
            curve: Curve::Line {
                start: c[i],
                end: c[(i + 1) % 4],
            },
        })
        .collect();
    let face = Face {
        loops: vec![(0..4).map(|e| uses(e, true)).collect()],
        surface: Surface::Plane {
            origin: c[0],
            u_axis: [10., 0., 6.],
            v_axis: [0., 0.2, 0.],
        },
        forward: true,
    };
    let strip = prepare(
        &Brep {
            shells: vec![Shell {
                vertices: c.to_vec(),
                edges,
                faces: vec![face],
            }],
        },
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[patch, strip],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let states: Vec<([f64; 2], Visibility)> = edge_line(&d, 1, 0)
        .pieces
        .iter()
        .map(|p| (p.t, p.visibility))
        .collect();
    assert!(
        states.iter().all(|(_, v)| *v == Visibility::Visible),
        "{states:?}"
    );
}

/// A spline straight but for its last digits is no circle: its distance from the centre of the one
/// through its points is rounded by more than it bows, so measuring it there says nothing. Seen
/// along itself, such an edge was drawn more than 1e12 mm long.
#[test]
fn a_spline_straight_to_rounding_is_drawn_where_it_is_from_any_side() {
    let (long, wide) = (113.8727, 56.8705);
    for bow in [1e-11, 1e-10, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4] {
        let shape = Brep {
            shells: vec![Shell {
                vertices: vec![[0.; 3], [long, 0., 0.], [0.5 * long, wide, 0.]],
                edges: vec![
                    Edge {
                        vertices: [0, 1],
                        curve: Curve::Spline {
                            knots: [[0.; 4], [1.; 4]].concat(),
                            points: vec![
                                [0.; 3],
                                [long / 3., bow, 0.],
                                [long * 2. / 3., bow, 0.],
                                [long, 0., 0.],
                            ],
                        },
                    },
                    Edge {
                        vertices: [1, 2],
                        curve: Curve::Line {
                            start: [long, 0., 0.],
                            end: [0.5 * long, wide, 0.],
                        },
                    },
                    Edge {
                        vertices: [2, 0],
                        curve: Curve::Line {
                            start: [0.5 * long, wide, 0.],
                            end: [0.; 3],
                        },
                    },
                ],
                faces: vec![Face {
                    loops: vec![vec![uses(0, true), uses(1, true), uses(2, true)]],
                    surface: Surface::Plane {
                        origin: [0.; 3],
                        u_axis: [1., 0., 0.],
                        v_axis: [0., 1., 0.],
                    },
                    forward: true,
                }],
            }],
        };
        let options = Options::default();
        for d in [
            Vec3::new(1., 0., 0.),
            Vec3::new(0., 0., -1.),
            Vec3::new(2., 3., -5.),
        ] {
            let view = View::new(d, Vec3::new(0., 0.6, 0.8)).unwrap();
            let defs = [prepare(&shape, &options).unwrap()];
            let scene = [identity(0, [0.; 3])];
            let d = hidden_lines(&defs, &scene, &view, &options, &never).unwrap();
            // Every drawn end within `bow` of the straight line between the curve's ends.
            let [a, b] = [Vec3::ZERO, Vec3::new(long, 0., 0.)].map(|p| view.screen(p));
            let mut reached = [false; 2];
            for g in edge_line(&d, 0, 0).pieces.iter().flat_map(|p| &p.geometry) {
                for q in [g.point_at(0.), g.point_at(0.5), g.point_at(1.)] {
                    let off = point_segment([q.x, q.y], a, b);
                    assert!(off <= bow + 1e-12, "bow {bow}: {g:?} is {off} off");
                    for (reached, [x, y]) in reached.iter_mut().zip([a, b]) {
                        *reached |= det::hypot(q.x - x, q.y - y) <= bow + 1e-12;
                    }
                }
            }
            assert_eq!(
                reached, [true; 2],
                "bow {bow}: the edge is drawn end to end"
            );
        }
    }
}

#[test]
fn a_nearly_straight_cubic_is_not_taken_for_a_huge_circle() {
    // x = 1000 t, y = 0.071 t - 0.113 t^2 + 0.042 t^3: within 0.002 mm of a circle of radius
    // about 1e7, which is 2e-10 of that radius but 2e-6 of the curve. Drawn as chords.
    let pts = [
        [0., 0., 0.],
        [1000. / 3., 0.071 / 3., 0.],
        [2000. / 3., 0.071 * 2. / 3. - 0.113 / 3., 0.],
        [1000., 0., 0.],
    ];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![[0.; 3], [1000., 0., 0.]],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::Spline {
                        knots: [[0.; 4], [1.; 4]].concat(),
                        points: pts.to_vec(),
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: [1000., 0., 0.],
                        end: [0.; 3],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&shape, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(
        edge_line(&d, 0, 0)
            .pieces
            .iter()
            .all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })),
        "{d:?}"
    );
}

#[test]
fn an_edge_dipping_behind_a_left_out_face_between_samples_is_uncertain() {
    // Under a freeform patch over x in [0, 10], y in [0, 1] (z within 1e-4 of zero, zero along
    // y = 0.5), a quadratic edge x = 10 t, y = 0.5, z = 20 (t - 0.0075)(t - 0.02375) dips
    // below the patch for t from 0.0075 to 0.02375, between its samples; its projection is
    // straight, so the screen never asks for more.
    let e = 1e-4;
    let p = [[0., 0., e], [10., 0., -e], [10., 1., e], [0., 1., -e]];
    let edges = (0..4)
        .map(|i| Edge {
            vertices: [i as u32, ((i + 1) % 4) as u32],
            curve: Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            },
        })
        .collect();
    let face = Face {
        loops: vec![(0..4).map(|e| uses(e, true)).collect()],
        surface: Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![vec![p[0], p[3]], vec![p[1], p[2]]],
        },
        forward: true,
    };
    let patch = prepare(
        &Brep {
            shells: vec![Shell {
                vertices: p.to_vec(),
                edges,
                faces: vec![face],
            }],
        },
        &Options::default(),
    )
    .unwrap();
    assert_eq!(patch.report.freeform_faces, vec![0]);
    // z = 20 t^2 - 0.625 t + 0.0035625 as a quadratic Bezier.
    let z = [0.0035625, 0.0035625 - 0.3125, 20. - 0.625 + 0.0035625];
    let c = [[0., 0.5, z[0]], [5., 0.5, z[1]], [10., 0.5, z[2]]];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![c[0], c[2]],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::Spline {
                        knots: vec![0., 0., 0., 1., 1., 1.],
                        points: c.to_vec(),
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: c[2],
                        end: c[0],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: c[0],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 0., 1.],
                },
                forward: true,
            }],
        }],
    };
    let curve = prepare(&shape, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[patch, curve],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let dip: Vec<&Piece> = edge_line(&d, 1, 0)
        .pieces
        .iter()
        .filter(|p| p.t[0] < 0.02 && p.t[1] > 0.01)
        .collect();
    assert!(!dip.is_empty());
    assert!(
        dip.iter().all(|p| p.visibility != Visibility::Visible),
        "{dip:?}"
    );
}

#[test]
fn an_arc_that_turns_back_is_drawn_as_chords() {
    // (10 (1 - u^2), 20 u) / (1 + u^2) with u = 10 (t^3 / 3 - t^2 / 4 + 0.04 t): on the circle
    // of radius 10, but u falls between t = 0.1 and 0.4, so the edge goes back down to
    // y = -0.533 before it turns on to 1.78 rad. No single arc draws that: chords, which reach
    // down there.
    let u3 = [0., 0.4 / 3., 0.8 / 3. - 2.5 / 3., 0.4 - 2.5 + 10. / 3.];
    let u = bernstein_product(&u3, &[1.; 4]);
    let uu = bernstein_product(&u3, &u3);
    let homogeneous: Vec<[f64; 4]> = (0..7)
        .map(|k| [10. * (1. - uu[k]), 20. * u[k], 0., 1. + uu[k]])
        .collect();
    let th = 2. * det::atan(u3[3]);
    let end = [10. * det::cos(th), 10. * det::sin(th), 0.];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![[10., 0., 0.], end],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::RationalSpline {
                        knots: [[0.; 7], [1.; 7]].concat(),
                        homogeneous,
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: end,
                        end: [10., 0., 0.],
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&shape, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let line = edge_line(&d, 0, 0);
    assert!(
        line.pieces
            .iter()
            .all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })),
        "{:?}",
        line.pieces
    );
    let low = line
        .pieces
        .iter()
        .flat_map(|p| p.geometry.iter())
        .map(|g| g.point_at(0.).y.min(g.point_at(1.).y))
        .fold(f64::MAX, f64::min);
    assert!(low < -0.5, "the chords reach down to y = {low}");
}

#[test]
fn a_closed_edge_that_turns_back_with_no_pieces_is_drawn_as_chords() {
    // Rational quadratic quarter arcs on the circle of radius 10: out from (10, 0) over the top
    // to (-10, 0), then back the same way. A closed edge on the circle, but only its upper half.
    // Its knot at the turn repeats past the degree, so it has no Bézier pieces and its turn
    // can't be certified: chords, not the whole circle.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let pts = [
        (10., 0., 1.),
        (10., 10., s),
        (0., 10., 1.),
        (-10., 10., s),
        (-10., 0., 1.),
        (-10., 0., 1.),
        (-10., 10., s),
        (0., 10., 1.),
        (10., 10., s),
        (10., 0., 1.),
    ];
    let homogeneous: Vec<[f64; 4]> = pts.iter().map(|&(x, y, w)| [x * w, y * w, 0., w]).collect();
    let knots = vec![0., 0., 0., 1., 1., 2., 2., 2., 3., 3., 4., 4., 4.];
    let start = [10., 0., 0.];
    let shape = Brep {
        shells: vec![Shell {
            vertices: vec![start],
            edges: vec![Edge {
                vertices: [0, 0],
                curve: Curve::RationalSpline { knots, homogeneous },
            }],
            faces: vec![Face {
                loops: vec![vec![uses(0, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&shape, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let line = edge_line(&d, 0, 0);
    assert!(
        line.pieces
            .iter()
            .all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })),
        "{:?}",
        line.pieces
    );
    let low = line
        .pieces
        .iter()
        .flat_map(|p| p.geometry.iter())
        .map(|g| g.point_at(0.).y.min(g.point_at(1.).y))
        .fold(f64::MAX, f64::min);
    assert!(low > -1e-6, "the lower half is drawn (down to y = {low})");
}

#[test]
fn a_cone_tip_trimmed_near_the_apex_is_only_its_tip() {
    // A cone record of slope 0.25 from its apex up to 10 m, trimmed by a circle at z = 1 to the
    // tip below it: a box edge at x = 40, z = 50 to 150, seen along +X, is in front of nothing.
    let tau = std::f64::consts::TAU;
    let tip = Brep {
        shells: vec![Shell {
            vertices: vec![[0.25, 0., 1.]],
            edges: vec![circle([0., 0., 1.], 0.25, 0)],
            faces: vec![Face {
                loops: vec![vec![uses(0, false)]],
                surface: Surface::Cone {
                    frame: frame_at([0.; 3]),
                    radius_at_origin: 0.,
                    half_angle: det::atan(0.25f64),
                    angle: [0., tau],
                    height: [0., 10_000.],
                },
                forward: true,
            }],
        }],
    };
    let tip = prepare(&tip, &Options::default()).unwrap();
    let bar = prepare(
        &cuboid([40., -1., 50.], [41., 1., 150.]),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(1., 0., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[tip, bar],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    // Edges 8 and 10 run along z at x = 40, the side facing the viewer.
    for e in [8, 10] {
        let states: Vec<Visibility> = edge_line(&d, 1, e)
            .pieces
            .iter()
            .map(|p| p.visibility)
            .collect();
        assert!(
            states.iter().all(|v| *v == Visibility::Visible),
            "edge {e}: {states:?}"
        );
    }
}

#[test]
fn an_edge_behind_a_left_out_freeform_face_is_uncertain_there() {
    // A freeform tube about the vertical line x = 10 (radius 2.5 at its ends, 2.75 halfway up,
    // a quadratic profile) in front of a long box edge at z = 5. Its silhouettes are left out,
    // so nothing cuts the edge where the tube covers it (x from 7.25 to 12.75); that part may
    // be hidden and must not come out visible.
    let tau = std::f64::consts::TAU;
    let profile = Curve::Spline {
        knots: vec![0., 0., 0., 1., 1., 1.],
        points: vec![[12.5, 0., 0.], [13., 0., 5.], [12.5, 0., 10.]],
    };
    let tube = Brep {
        shells: vec![Shell {
            vertices: vec![[12.5, 0., 0.], [12.5, 0., 10.]],
            edges: vec![
                circle([10., 0., 0.], 2.5, 0),
                circle([10., 0., 10.], 2.5, 1),
                Edge {
                    vertices: [0, 1],
                    curve: profile.clone(),
                },
            ],
            faces: vec![Face {
                loops: vec![vec![
                    uses(0, true),
                    uses(2, true),
                    uses(1, false),
                    uses(2, false),
                ]],
                surface: Surface::Revolution {
                    profile: Box::new(profile),
                    origin: [10., 0., 0.],
                    axis: [0., 0., 1.],
                    angle: [0., tau],
                },
                forward: true,
            }],
        }],
    };
    let tube = prepare(&tube, &Options::default()).unwrap();
    assert_eq!(tube.report.freeform_faces, vec![0]);
    let bar = prepare(&cuboid([-50., 4., 4.], [50., 6., 5.]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[tube, bar],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    // Edge 2 joins corners 4 (-50, 4, 5) and 5 (50, 4, 5): x = 100 t - 50.
    for p in &edge_line(&d, 1, 2).pieces {
        let (x0, x1) = (100. * p.t[0] - 50., 100. * p.t[1] - 50.);
        if x1 > 7.25 && x0 < 12.75 {
            assert_ne!(p.visibility, Visibility::Visible, "x {x0}..{x1}");
        }
        if x1 < 6. || x0 > 14. {
            assert_eq!(p.visibility, Visibility::Visible, "x {x0}..{x1}");
        }
    }
}

#[test]
fn a_sloping_edge_that_runs_behind_a_left_out_face_is_uncertain() {
    // Over the twisted patch (z = 0.5 along y = 0), seen from above, a sloping strip's edge runs
    // from (-4, 0, 2) down to (4, 0, 0.4): in front of the patch at its middle, behind it past
    // x = 3.5. All of it lies in the patch's screen box, so nothing cuts it there.
    let patch = prepare(&twisted_patch(), &Options::default()).unwrap();
    let c = [[-4., 0., 2.], [4., 0., 0.4], [4., 0.2, 0.4], [-4., 0.2, 2.]];
    let edges = (0..4)
        .map(|i| Edge {
            vertices: [i as u32, ((i + 1) % 4) as u32],
            curve: Curve::Line {
                start: c[i],
                end: c[(i + 1) % 4],
            },
        })
        .collect();
    let face = Face {
        loops: vec![(0..4).map(|e| uses(e, true)).collect()],
        surface: Surface::Plane {
            origin: c[0],
            u_axis: [8., 0., -1.6],
            v_axis: [0., 0.2, 0.],
        },
        forward: true,
    };
    let strip = prepare(
        &Brep {
            shells: vec![Shell {
                vertices: c.to_vec(),
                edges,
                faces: vec![face],
            }],
        },
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[patch, strip],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for p in &edge_line(&d, 1, 0).pieces {
        if 8. * p.t[1] - 4. > 3.6 {
            assert_ne!(p.visibility, Visibility::Visible, "{p:?}");
        }
    }
}

#[test]
fn a_spline_on_a_double_cone_is_recognised_only_on_one_side_of_the_tip() {
    // Scale a unit quarter circle at z=1 by (v - centre)^2 + minimum.
    // For -0.01 the patch crosses the tip between the recognition nodes.
    // For +0.01 it stays on one side despite a negative middle control.
    let centre = 0.6085;
    for (minimum, kind, clamped) in [
        (0.01, "cone", true),
        (-0.01, "other", true),
        (1e-6, "cone", true),
        (-1e-6, "other", true),
        (0.01, "cone", false),
        (-0.01, "other", false),
    ] {
        let start = centre * centre + minimum;
        let [a, b, c] = [start, start - centre, start + 1.0 - 2.0 * centre];
        // The ends of this uniform quadratic span are the averages of adjacent
        // controls, so both knot vectors represent the same height polynomial.
        let (v_knots, heights) = if clamped {
            (vec![0., 0., 0., 1., 1., 1.], [a, b, c])
        } else {
            (vec![-2., -1., 0., 1., 2., 3.], [2. * a - b, b, 2. * c - b])
        };
        let arc = [
            (1., 0., 1.),
            (1., 1., std::f64::consts::FRAC_1_SQRT_2),
            (0., 1., 1.),
        ];
        let homogeneous = arc
            .into_iter()
            .map(|(x, y, w)| heights.map(|h| [x * h * w, y * h * w, h * w, w]).to_vec())
            .collect();
        let body = k::Brep {
            vertices: vec![],
            edges: vec![],
            faces: vec![k::Face {
                surface: k::Surface::RationalSpline {
                    u_knots: vec![0., 0., 0., 1., 1., 1.],
                    v_knots,
                    homogeneous,
                },
                nurbs: None,
                domain: [[0., 1.], [0., 1.]],
                loops: vec![],
                bound: 0.,
            }],
        };
        let patch = super::prepare(&body, &Options::default()).unwrap();
        assert_eq!(
            patch.report.surfaces.get(kind),
            Some(&1),
            "minimum {minimum}: {:?}",
            patch.report
        );
    }
}

#[test]
fn a_torus_stored_as_a_rational_spline_patch_is_recognised() {
    // The patch of a torus R 20, r 5 with longitude and meridian both from -pi/4 to pi/4, as a
    // degree (2, 2) rational spline, seen along the axis: a torus, not a freeform face, and the
    // outer equator inside it is an exact silhouette arc of radius 25.
    let (big, small) = (20., 5.);
    let q = std::f64::consts::FRAC_PI_4;
    let s2 = std::f64::consts::SQRT_2;
    // The unit arc from -45 to 45 degrees: its control points and weights.
    let arc = [
        ([det::cos(q), -det::sin(q)], 1.),
        ([s2, 0.], det::cos(q)),
        ([det::cos(q), det::sin(q)], 1.),
    ];
    let homogeneous: Vec<Vec<[f64; 4]>> = arc
        .iter()
        .map(|(ci, wi)| {
            arc.iter()
                .map(|(mj, wj)| {
                    let (rho, h, w) = (big + small * mj[0], small * mj[1], wi * wj);
                    [rho * ci[0] * w, rho * ci[1] * w, h * w, w]
                })
                .collect()
        })
        .collect();
    let at = |t: f64, f: f64| {
        [
            (big + small * det::cos(f)) * det::cos(t),
            (big + small * det::cos(f)) * det::sin(t),
            small * det::sin(f),
        ]
    };
    let parallel = |f: f64| k::Frame {
        origin: [0., 0., small * det::sin(f)],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    let meridian = |t: f64| k::Frame {
        origin: [big * det::cos(t), big * det::sin(t), 0.],
        x_axis: [det::cos(t), det::sin(t), 0.],
        y_axis: [0., 0., 1.],
    };
    let edges = vec![
        Edge {
            vertices: [0, 1],
            curve: Curve::CircleArc {
                frame: parallel(-q),
                radius: big + small * det::cos(q),
                angle: [-q, q],
            },
        },
        Edge {
            vertices: [1, 2],
            curve: Curve::CircleArc {
                frame: meridian(q),
                radius: small,
                angle: [-q, q],
            },
        },
        Edge {
            vertices: [3, 2],
            curve: Curve::CircleArc {
                frame: parallel(q),
                radius: big + small * det::cos(q),
                angle: [-q, q],
            },
        },
        Edge {
            vertices: [0, 3],
            curve: Curve::CircleArc {
                frame: meridian(-q),
                radius: small,
                angle: [-q, q],
            },
        },
    ];
    let face = Face {
        loops: vec![vec![
            uses(0, true),
            uses(1, true),
            uses(2, false),
            uses(3, false),
        ]],
        surface: Surface::RationalSpline {
            u_knots: vec![0., 0., 0., 1., 1., 1.],
            v_knots: vec![0., 0., 0., 1., 1., 1.],
            homogeneous,
        },
        forward: true,
    };
    let patch = Brep {
        shells: vec![Shell {
            vertices: vec![at(-q, -q), at(q, -q), at(q, q), at(-q, q)],
            edges,
            faces: vec![face],
        }],
    };
    let def = prepare(&patch, &Options::default()).unwrap();
    assert!(def.report.freeform_faces.is_empty(), "{:?}", def.report);
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(d.unsupported.is_empty());
    let mut length = 0.;
    for p in silhouette_pieces(&d) {
        assert_eq!(p.accuracy, CurveAccuracy::Analytic);
        for g in &p.geometry {
            for k in 0..=8 {
                assert!(
                    (g.point_at(k as f64 / 8.).len() - 25.).abs() < 1e-6,
                    "{g:?}"
                );
            }
            length += (0..16)
                .map(|k| {
                    g.point_at(k as f64 / 16.)
                        .dist(g.point_at((k + 1) as f64 / 16.))
                })
                .sum::<f64>();
        }
    }
    assert!(
        (length - 25. * std::f64::consts::FRAC_PI_2).abs() < 0.01,
        "{length} mm of outline"
    );
}

#[test]
fn a_torus_patch_with_a_bump_in_a_narrow_knot_span_is_not_taken_for_a_torus() {
    // The torus patch R 20, r 5 again, its longitude in three spans, the middle one 0.002 of
    // the parameters wide; one control point there pushed out by 0.2 %. Between the sample
    // grid's points, but not between the checks on every knot span.
    let (big, small) = (20., 5.);
    let q = std::f64::consts::FRAC_PI_4;
    let s2 = std::f64::consts::SQRT_2;
    let ts = [-q, -q + 0.3, -q + 0.5, q];
    let mut lon: Vec<([f64; 2], f64)> = vec![([det::cos(ts[0]), det::sin(ts[0])], 1.)];
    for w in ts.windows(2) {
        let (m, h) = (0.5 * (w[0] + w[1]), 0.5 * (w[1] - w[0]));
        lon.push((
            [det::cos(m) / det::cos(h), det::sin(m) / det::cos(h)],
            det::cos(h),
        ));
        lon.push(([det::cos(w[1]), det::sin(w[1])], 1.));
    }
    let mer = [
        ([det::cos(q), -det::sin(q)], 1.),
        ([s2, 0.], det::cos(q)),
        ([det::cos(q), det::sin(q)], 1.),
    ];
    let homogeneous: Vec<Vec<[f64; 4]>> = lon
        .iter()
        .enumerate()
        .map(|(i, (ci, wi))| {
            mer.iter()
                .enumerate()
                .map(|(j, (mj, wj))| {
                    let bump = if (i, j) == (3, 1) { 1.002 } else { 1. };
                    let (rho, h, w) = ((big + small * mj[0]) * bump, small * mj[1], wi * wj);
                    [rho * ci[0] * w, rho * ci[1] * w, h * w, w]
                })
                .collect()
        })
        .collect();
    let at = |t: f64, f: f64| {
        [
            (big + small * det::cos(f)) * det::cos(t),
            (big + small * det::cos(f)) * det::sin(t),
            small * det::sin(f),
        ]
    };
    let parallel = |f: f64| k::Frame {
        origin: [0., 0., small * det::sin(f)],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    let meridian = |t: f64| k::Frame {
        origin: [big * det::cos(t), big * det::sin(t), 0.],
        x_axis: [det::cos(t), det::sin(t), 0.],
        y_axis: [0., 0., 1.],
    };
    let edges = vec![
        Edge {
            vertices: [0, 1],
            curve: Curve::CircleArc {
                frame: parallel(-q),
                radius: big + small * det::cos(q),
                angle: [-q, q],
            },
        },
        Edge {
            vertices: [1, 2],
            curve: Curve::CircleArc {
                frame: meridian(q),
                radius: small,
                angle: [-q, q],
            },
        },
        Edge {
            vertices: [3, 2],
            curve: Curve::CircleArc {
                frame: parallel(q),
                radius: big + small * det::cos(q),
                angle: [-q, q],
            },
        },
        Edge {
            vertices: [0, 3],
            curve: Curve::CircleArc {
                frame: meridian(-q),
                radius: small,
                angle: [-q, q],
            },
        },
    ];
    let face = Face {
        loops: vec![vec![
            uses(0, true),
            uses(1, true),
            uses(2, false),
            uses(3, false),
        ]],
        surface: Surface::RationalSpline {
            u_knots: vec![0., 0., 0., 0.1, 0.1, 0.102, 0.102, 1., 1., 1.],
            v_knots: vec![0., 0., 0., 1., 1., 1.],
            homogeneous,
        },
        forward: true,
    };
    let patch = Brep {
        shells: vec![Shell {
            vertices: vec![at(-q, -q), at(q, -q), at(q, q), at(-q, q)],
            edges,
            faces: vec![face],
        }],
    };
    let def = prepare(&patch, &Options::default()).unwrap();
    assert_eq!(def.report.freeform_faces, vec![0], "{:?}", def.report);
}

#[test]
fn a_big_circle_passing_behind_a_thin_left_out_face_is_uncertain_there() {
    // A disc of radius 5000 whose edge passes under a freeform tube (radius 0.01 to about
    // 0.02, a cubic profile) lying along Y over (5000, 0), with a cube 9 km away making the scene coarse. The edge is turned so
    // that its samples on either side of the tube are 30 mm away at x = 4999.905: the chord
    // between them misses the tube's box by less than its sag, crossing none of its sides.
    let tau = std::f64::consts::TAU;
    let turn = 8.5 * std::f64::consts::PI / 256.;
    let (c, sn) = (det::cos(turn), det::sin(turn));
    let frame = k::Frame {
        origin: [0.; 3],
        x_axis: [-c, -sn, 0.],
        y_axis: [sn, -c, 0.],
    };
    let disc = Brep {
        shells: vec![Shell {
            vertices: vec![[-5000. * c, -5000. * sn, 0.]],
            edges: vec![Edge {
                vertices: [0, 0],
                curve: Curve::CircleArc {
                    frame,
                    radius: 5000.,
                    angle: [0., tau],
                },
            }],
            faces: vec![Face {
                loops: vec![vec![uses(0, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let profile = Curve::Spline {
        knots: vec![0., 0., 0., 0., 1., 1., 1., 1.],
        points: vec![
            [5000.01, -100., 1.],
            [5000.03, -33., 1.],
            [5000.01, 33., 1.],
            [5000.01, 100., 1.],
        ],
    };
    let end = |y: f64, v: u32| Edge {
        vertices: [v, v],
        curve: Curve::CircleArc {
            frame: k::Frame {
                origin: [5000., y, 1.],
                x_axis: [1., 0., 0.],
                y_axis: [0., 0., 1.],
            },
            radius: 0.01,
            angle: [0., tau],
        },
    };
    let tube = Brep {
        shells: vec![Shell {
            vertices: vec![[5000.01, -100., 1.], [5000.01, 100., 1.]],
            edges: vec![
                end(-100., 0),
                end(100., 1),
                Edge {
                    vertices: [0, 1],
                    curve: profile.clone(),
                },
            ],
            faces: vec![Face {
                loops: vec![vec![
                    uses(0, true),
                    uses(2, true),
                    uses(1, false),
                    uses(2, false),
                ]],
                surface: Surface::Revolution {
                    profile: Box::new(profile),
                    origin: [5000., 0., 1.],
                    axis: [0., 1., 0.],
                    angle: [0., tau],
                },
                forward: true,
            }],
        }],
    };
    let defs = [
        prepare(&tube, &Options::default()).unwrap(),
        prepare(&disc, &Options::default()).unwrap(),
        prepare(
            &cuboid([9e6, 0., 0.], [9e6 + 1., 1., 1.]),
            &Options::default(),
        )
        .unwrap(),
    ];
    assert_eq!(defs[0].report.freeform_faces, vec![0]);
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &defs,
        &[
            identity(0, [0.; 3]),
            identity(1, [0.; 3]),
            identity(2, [0.; 3]),
        ],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    // The disc's edge reaches (5000, 0) at the parameter pi - turn.
    let at = std::f64::consts::PI - turn;
    let under: Vec<&Piece> = edge_line(&d, 1, 0)
        .pieces
        .iter()
        .filter(|p| p.t[0] <= at && p.t[1] >= at)
        .collect();
    assert!(!under.is_empty());
    assert!(
        under.iter().all(|p| p.visibility != Visibility::Visible),
        "{under:?}"
    );
}

#[test]
fn a_torus_in_two_halves_keeps_whole_outlines_with_fine_trims() {
    // Seen along (0, 1, -1) the traced outline's chords stand up to their deviation off the
    // torus; with a finer trim (768 samples a span) the boundary tolerance is smaller than
    // that, and the outline must still not break into gaps.
    let def = |n: usize| {
        prepare(
            &torus(20., 5.),
            &Options {
                trim_samples: n,
                ..Options::default()
            },
        )
        .unwrap()
    };
    let view = View::new(Vec3::new(0., 1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let count = |n: usize| {
        hidden_lines(
            &[def(n)],
            &[identity(0, [0.; 3])],
            &view,
            &Options {
                trim_samples: n,
                ..Options::default()
            },
            &never,
        )
        .unwrap()
        .stats
        .silhouettes
    };
    assert_eq!(count(768), count(256));
}

#[test]
fn an_arc_folding_back_under_a_left_out_face_seen_edge_on_is_uncertain_there() {
    // An arc of radius 10000 in the XZ plane, seen from above: its projection lies on the X axis
    // and turns back at x = 10000 a quarter of the way into its first sample step, so the chord
    // between its first samples (x 9999.953 and 9999.577) has no sag and stops short of the
    // turn. A tiny freeform patch above x = 10000 covers the turn. The arc's angles are counted
    // from 0 and from 8 pi.
    for turns in [0., 4.] {
        folding_arc_under_a_patch(turns * std::f64::consts::TAU);
    }
}

fn folding_arc_under_a_patch(offset: f64) {
    let step = std::f64::consts::PI / 256.;
    let ta = -step / 4. + offset;
    let frame = k::Frame {
        origin: [0.; 3],
        x_axis: [1., 0., 0.],
        y_axis: [0., 0., 1.],
    };
    let at = |t: f64| [10000. * det::cos(t), 0., 10000. * det::sin(t)];
    let (start, end) = (at(ta), at(ta + std::f64::consts::PI / 8.));
    let arc = Brep {
        shells: vec![Shell {
            vertices: vec![start, end],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::CircleArc {
                        frame,
                        radius: 10000.,
                        angle: [ta, ta + std::f64::consts::PI / 8.],
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: end,
                        end: start,
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 0., 1.],
                },
                forward: true,
            }],
        }],
    };
    let (x0, x1, y0, y1) = (9999.98, 10000.02, -0.02, 0.02);
    let p = [
        [x0, y0, 1.],
        [x1, y0, 1.0004],
        [x1, y1, 1.],
        [x0, y1, 1.0004],
    ];
    let edges = (0..4)
        .map(|i| Edge {
            vertices: [i as u32, ((i + 1) % 4) as u32],
            curve: Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            },
        })
        .collect();
    let face = Face {
        loops: vec![(0..4).map(|e| uses(e, true)).collect()],
        surface: Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![vec![p[0], p[3]], vec![p[1], p[2]]],
        },
        forward: true,
    };
    let patch = Brep {
        shells: vec![Shell {
            vertices: p.to_vec(),
            edges,
            faces: vec![face],
        }],
    };
    let defs = [
        prepare(&patch, &Options::default()).unwrap(),
        prepare(&arc, &Options::default()).unwrap(),
    ];
    assert_eq!(defs[0].report.freeform_faces, vec![0]);
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &defs,
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let turn: Vec<&Piece> = edge_line(&d, 1, 0)
        .pieces
        .iter()
        .filter(|p| p.t[0] <= offset && p.t[1] >= offset)
        .collect();
    assert!(!turn.is_empty());
    assert!(
        turn.iter().all(|p| p.visibility != Visibility::Visible),
        "{turn:?}"
    );
}

#[test]
fn a_left_out_face_curling_over_its_own_edge_makes_it_uncertain() {
    // A freeform patch X = 1000 u (u - 0.5), Y = 8000 v, Z = 0.01 u seen from above: at u = 0.5
    // it passes back over its own edge u = 0, 0.005 mm above it, closer than the own-face
    // margin of the ray test. The edge may be hidden.
    let (a, b, c) = ([0., 0.], [-250., 0.005], [500., 0.01]);
    let at = |q: [f64; 2], y: f64| [q[0], y, q[1]];
    let edges = vec![
        Edge {
            vertices: [0, 1],
            curve: Curve::Spline {
                knots: vec![0., 0., 0., 1., 1., 1.],
                points: vec![at(a, 0.), at(b, 0.), at(c, 0.)],
            },
        },
        Edge {
            vertices: [1, 2],
            curve: Curve::Line {
                start: at(c, 0.),
                end: at(c, 8000.),
            },
        },
        Edge {
            vertices: [3, 2],
            curve: Curve::Spline {
                knots: vec![0., 0., 0., 1., 1., 1.],
                points: vec![at(a, 8000.), at(b, 8000.), at(c, 8000.)],
            },
        },
        Edge {
            vertices: [0, 3],
            curve: Curve::Line {
                start: at(a, 0.),
                end: at(a, 8000.),
            },
        },
    ];
    let face = Face {
        loops: vec![vec![
            uses(0, true),
            uses(1, true),
            uses(2, false),
            uses(3, false),
        ]],
        surface: Surface::Spline {
            u_knots: vec![0., 0., 0., 1., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![
                vec![at(a, 0.), at(a, 8000.)],
                vec![at(b, 0.), at(b, 8000.)],
                vec![at(c, 0.), at(c, 8000.)],
            ],
        },
        forward: true,
    };
    let sheet = Brep {
        shells: vec![Shell {
            vertices: vec![at(a, 0.), at(c, 0.), at(c, 8000.), at(a, 8000.)],
            edges,
            faces: vec![face],
        }],
    };
    let def = prepare(&sheet, &Options::default()).unwrap();
    assert_eq!(def.report.freeform_faces, vec![0]);
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let states: Vec<Visibility> = edge_line(&d, 0, 3)
        .pieces
        .iter()
        .map(|p| p.visibility)
        .collect();
    assert!(
        states.iter().all(|v| *v != Visibility::Visible),
        "{states:?}"
    );
}

#[test]
fn a_plate_just_above_a_box_in_a_large_scene_is_not_looked_through() {
    // A box with its top at z = 0, a larger plate 0.005 mm above it and a cube 1e7 mm away:
    // the box's top edges are under the plate and must not come out visible.
    let defs = [
        prepare(&cuboid([0., 0., -10.], [10., 10., 0.]), &Options::default()).unwrap(),
        prepare(
            &cuboid([-5., -5., 0.005], [15., 15., 0.007]),
            &Options::default(),
        )
        .unwrap(),
        prepare(
            &cuboid([1e7, 0., 0.], [1e7 + 1., 1., 1.]),
            &Options::default(),
        )
        .unwrap(),
    ];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &defs,
        &[
            identity(0, [0.; 3]),
            identity(1, [0.; 3]),
            identity(2, [0.; 3]),
        ],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    // Edges 2, 3, 6 and 7 of the box run along its top face.
    for e in [2, 3, 6, 7] {
        let states: Vec<Visibility> = edge_line(&d, 0, e)
            .pieces
            .iter()
            .map(|p| p.visibility)
            .collect();
        assert!(
            states.iter().all(|v| *v != Visibility::Visible),
            "edge {e}: {states:?}"
        );
    }
}

#[test]
fn a_sphere_with_a_spline_band_between_record_caps_is_one_sphere() {
    // A sphere of radius 10: a rational spline band all the way round between the latitudes
    // -45 and 45 degrees, and two sphere records as caps, meeting at circles of radius 7.07.
    // The band is recognised as the same sphere, so those circles are seams: seen along the
    // axis only the outline of radius 10 is drawn.
    let (r, q, s) = (
        10.,
        std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_1_SQRT_2,
    );
    let ring = [
        ([1., 0.], 1.),
        ([1., 1.], s),
        ([0., 1.], 1.),
        ([-1., 1.], s),
        ([-1., 0.], 1.),
        ([-1., -1.], s),
        ([0., -1.], 1.),
        ([1., -1.], s),
        ([1., 0.], 1.),
    ];
    let lat = [
        ([r * det::cos(q), -r * det::sin(q)], 1.),
        ([r / det::cos(q), 0.], det::cos(q)),
        ([r * det::cos(q), r * det::sin(q)], 1.),
    ];
    let homogeneous: Vec<Vec<[f64; 4]>> = ring
        .iter()
        .map(|(ci, wi)| {
            lat.iter()
                .map(|(pj, wj)| {
                    [
                        pj[0] * ci[0] * wi * wj,
                        pj[0] * ci[1] * wi * wj,
                        pj[1] * wi * wj,
                        wi * wj,
                    ]
                })
                .collect()
        })
        .collect();
    let z = r * det::sin(q);
    let rho = r * det::cos(q);
    let tau = std::f64::consts::TAU;
    let half = std::f64::consts::FRAC_PI_2;
    let cap = |latitude: [f64; 2], e: u32, forward: bool| Face {
        loops: vec![vec![uses(e, forward)]],
        surface: Surface::Sphere {
            frame: frame_at([0.; 3]),
            radius: r,
            longitude: [0., tau],
            latitude,
        },
        forward: true,
    };
    let band = Face {
        loops: vec![vec![uses(0, true)], vec![uses(1, false)]],
        surface: Surface::RationalSpline {
            u_knots: vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.],
            v_knots: vec![0., 0., 0., 1., 1., 1.],
            homogeneous,
        },
        forward: true,
    };
    let body = Brep {
        shells: vec![Shell {
            vertices: vec![[rho, 0., -z], [rho, 0., z]],
            edges: vec![circle([0., 0., -z], rho, 0), circle([0., 0., z], rho, 1)],
            faces: vec![band, cap([q, half], 1, true), cap([-half, -q], 0, false)],
        }],
    };
    let def = prepare(&body, &Options::default()).unwrap();
    assert_eq!(
        def.report.surfaces.get("sphere"),
        Some(&3),
        "{:?}",
        def.report
    );
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for p in pieces(&d).filter(|p| p.visibility == Visibility::Visible && !p.covered) {
        for g in &p.geometry {
            let radius = g.point_at(0.5).len();
            assert!((radius - 10.).abs() < 1e-6, "a line at radius {radius}");
        }
    }
}

#[test]
fn chords_of_a_racing_circle_stay_within_their_stated_deviation() {
    // z^6 / |z|^6 with z = 0.01 (1 - t) + (1 + i sqrt 3) t: the unit circle, its weights
    // 1e-12 to 64 apart, so drawn as chords; a cube 9 km away makes the scene coarse. Every
    // point of the circle must lie within the chords' stated deviation of them.
    let c1 = (1f64, 3f64.sqrt());
    let mut num = Vec::new();
    let mut pw = (1f64, 0f64);
    for k in 0..=6 {
        num.push((
            det::powi(0.01f64, 6 - k) * pw.0,
            det::powi(0.01f64, 6 - k) * pw.1,
        ));
        pw = (pw.0 * c1.0 - pw.1 * c1.1, pw.0 * c1.1 + pw.1 * c1.0);
    }
    let q = [1e-4, 0.01, 4.];
    let w = bernstein_product(&bernstein_product(&q, &q), &q);
    let homogeneous: Vec<[f64; 4]> = num
        .iter()
        .zip(&w)
        .map(|((re, im), w)| [*re, *im, 0., *w])
        .collect();
    let disc = Brep {
        shells: vec![Shell {
            vertices: vec![[1., 0., 0.]],
            edges: vec![Edge {
                vertices: [0, 0],
                curve: Curve::RationalSpline {
                    knots: [[0.; 7], [1.; 7]].concat(),
                    homogeneous,
                },
            }],
            faces: vec![Face {
                loops: vec![vec![uses(0, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let defs = [
        prepare(&disc, &Options::default()).unwrap(),
        prepare(
            &cuboid([9e6, 0., 0.], [9e6 + 1., 1., 1.]),
            &Options::default(),
        )
        .unwrap(),
    ];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &defs,
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let line = edge_line(&d, 0, 0);
    if turn_or_chords(line.pieces.iter()).is_some() {
        return;
    }
    let dev = line
        .pieces
        .iter()
        .filter_map(|p| {
            if let CurveAccuracy::Sampled {
                max_sample_deviation_mm: v,
            } = p.accuracy
            {
                Some(v)
            } else {
                None
            }
        })
        .fold(0., f64::max);
    let chords: Vec<(Vec2, Vec2)> = line
        .pieces
        .iter()
        .flat_map(|p| p.geometry.iter())
        .filter_map(|g| {
            if let Seg2::Line { a, b } = *g {
                Some((a, b))
            } else {
                None
            }
        })
        .collect();
    for k in 0..720 {
        let t = std::f64::consts::TAU * k as f64 / 720.;
        let q = Vec2::new(det::cos(t), det::sin(t));
        let gap = chords
            .iter()
            .map(|(a, b)| point_segment([q.x, q.y], [a.x, a.y], [b.x, b.y]))
            .fold(f64::MAX, f64::min);
        assert!(
            gap <= dev + 1e-6,
            "({}, {}) is {gap} mm from the chords, stated {dev}",
            q.x,
            q.y
        );
    }
}

#[test]
fn a_big_arc_is_cut_where_it_meets_a_left_out_faces_box() {
    // An arc of radius 10000 (angles -pi/8 to 0) under a freeform tube lying along Y at
    // x = 9990 (radius about 2.5, a cubic profile), a cube 9 km away making the scene coarse:
    // no visible piece of the arc may reach under the tube.
    let tau = std::f64::consts::TAU;
    let a0 = -std::f64::consts::PI / 8.;
    let (start, end) = (
        [10000. * det::cos(a0), 10000. * det::sin(a0), 0.],
        [10000., 0., 0.],
    );
    let arc = Brep {
        shells: vec![Shell {
            vertices: vec![start, end],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    curve: Curve::CircleArc {
                        frame: frame_at([0.; 3]),
                        radius: 10000.,
                        angle: [a0, 0.],
                    },
                },
                Edge {
                    vertices: [1, 0],
                    curve: Curve::Line {
                        start: end,
                        end: start,
                    },
                },
            ],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(1, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let x = 9990.;
    let profile = Curve::Spline {
        knots: vec![0., 0., 0., 0., 1., 1., 1., 1.],
        points: vec![
            [x + 2.5, -4000., 1.],
            [x + 2.504, -4000. / 3., 1.],
            [x + 2.5, 2000. / 3., 1.],
            [x + 2.5, 3000., 1.],
        ],
    };
    let end_circle = |y: f64, v: u32| Edge {
        vertices: [v, v],
        curve: Curve::CircleArc {
            frame: k::Frame {
                origin: [x, y, 1.],
                x_axis: [1., 0., 0.],
                y_axis: [0., 0., 1.],
            },
            radius: 2.5,
            angle: [0., tau],
        },
    };
    let tube = Brep {
        shells: vec![Shell {
            vertices: vec![[x + 2.5, -4000., 1.], [x + 2.5, 3000., 1.]],
            edges: vec![
                end_circle(-4000., 0),
                end_circle(3000., 1),
                Edge {
                    vertices: [0, 1],
                    curve: profile.clone(),
                },
            ],
            faces: vec![Face {
                loops: vec![vec![
                    uses(0, true),
                    uses(2, true),
                    uses(1, false),
                    uses(2, false),
                ]],
                surface: Surface::Revolution {
                    profile: Box::new(profile),
                    origin: [x, 0., 1.],
                    axis: [0., 1., 0.],
                    angle: [0., tau],
                },
                forward: true,
            }],
        }],
    };
    let defs = [
        prepare(&tube, &Options::default()).unwrap(),
        prepare(&arc, &Options::default()).unwrap(),
        prepare(
            &cuboid([9e6, 0., 0.], [9e6 + 1., 1., 1.]),
            &Options::default(),
        )
        .unwrap(),
    ];
    assert_eq!(defs[0].report.freeform_faces, vec![0]);
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &defs,
        &[
            identity(0, [0.; 3]),
            identity(1, [0.; 3]),
            identity(2, [0.; 3]),
        ],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for p in edge_line(&d, 1, 0)
        .pieces
        .iter()
        .filter(|p| p.visibility == Visibility::Visible)
    {
        for k in 0..=400 {
            let t = p.t[0] + (p.t[1] - p.t[0]) * k as f64 / 400.;
            let (px, py) = (10000. * det::cos(t), 10000. * det::sin(t));
            let under = px > x - 2.5 && px < x + 2.5 && py > -4000. && py < 3000.;
            assert!(!under, "visible at ({px}, {py}), t {t}, piece {:?}", p.t);
        }
    }
}

#[test]
fn narrow_torus_strips_keep_their_outline() {
    // Two strips of a torus R 20, r 10 between the meridian angles 0.3002, 0.3005 and 0.3008,
    // seen from the side: each side of the outline is a 0.006 mm piece of the circle traced on
    // the whole torus, whose chords are far longer than the strips are wide.
    let tau = std::f64::consts::TAU;
    let ring =
        |phi: f64, v: u32| circle([0., 0., 10. * det::sin(phi)], 20. + 10. * det::cos(phi), v);
    let strip = |m: [f64; 2], e: [u32; 2]| Face {
        loops: vec![vec![uses(e[0], true)], vec![uses(e[1], false)]],
        surface: Surface::Torus {
            frame: frame_at([0.; 3]),
            major_radius: 20.,
            minor_radius: 10.,
            longitude: [0., tau],
            meridian: m,
        },
        forward: true,
    };
    let phis: [f64; 3] = [0.3002, 0.3005, 0.3008];
    let body = Brep {
        shells: vec![Shell {
            vertices: phis
                .iter()
                .map(|p| [20. + 10. * det::cos(*p), 0., 10. * det::sin(*p)])
                .collect(),
            edges: vec![ring(phis[0], 0), ring(phis[1], 1), ring(phis[2], 2)],
            faces: vec![
                strip([phis[0], phis[1]], [0, 1]),
                strip([phis[1], phis[2]], [1, 2]),
            ],
        }],
    };
    let def = prepare(&body, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for side in [-1., 1.] {
        let drawn: f64 = silhouette_pieces(&d)
            .iter()
            .filter(|p| p.visibility == Visibility::Visible && !p.covered)
            .flat_map(|p| p.geometry.iter())
            .filter(|g| g.point_at(0.5).x * side > 0.)
            .map(|g| g.point_at(0.).dist(g.point_at(1.)))
            .sum();
        assert!(
            (drawn - 0.006).abs() < 1e-4,
            "side {side}: {drawn} mm of outline"
        );
    }
}

#[test]
fn mirrored_placements_bad_indices_and_bad_views_are_refused() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let mirror = Placement {
        body: 0,
        rotation: [
            Vec3::new(-1., 0., 0.),
            Vec3::new(0., 1., 0.),
            Vec3::new(0., 0., 1.),
        ],
        translation: Vec3::new(0., 0., 0.),
    };
    let defs = [def];
    assert!(matches!(
        hidden_lines(&defs, &[mirror], &view, &Options::default(), &never),
        Err(HlrError::Invalid(_))
    ));
    assert!(matches!(
        hidden_lines(
            &defs,
            &[identity(3, [0.; 3])],
            &view,
            &Options::default(),
            &never
        ),
        Err(HlrError::Invalid(_))
    ));
    assert!(matches!(
        hidden_lines(
            &defs,
            &[identity(0, [f64::NAN, 0., 0.])],
            &view,
            &Options::default(),
            &never
        ),
        Err(HlrError::Invalid(_))
    ));
    assert!(View::new(Vec3::new(0., 0., 0.), Vec3::new(0., 0., 1.)).is_err());
    assert!(View::new(Vec3::new(0., 0., 1.), Vec3::new(0., 0., 2.)).is_err());
}

#[test]
fn cancellation_and_budgets_return_errors() {
    let def = prepare(&cylinder(10., 30.), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -0.7, -0.4), Vec3::new(0., 0., 1.)).unwrap();
    let defs = [def];
    let scene = [identity(0, [0.; 3]), identity(0, [5., 0., 0.])];
    assert!(matches!(
        hidden_lines(&defs, &scene, &view, &Options::default(), &|| true),
        Err(HlrError::Cancelled)
    ));
    assert!(matches!(
        hidden_lines(
            &defs,
            &scene,
            &view,
            &Options {
                max_rays: 3,
                ..Options::default()
            },
            &never
        ),
        Err(HlrError::Budget(_))
    ));
    assert!(matches!(
        hidden_lines(
            &defs,
            &scene,
            &view,
            &Options {
                max_tracks: 1,
                ..Options::default()
            },
            &never
        ),
        Err(HlrError::Budget(_))
    ));
}

#[test]
fn two_touching_boxes_draw_each_shared_edge_once() {
    let a = prepare(&cuboid([0.; 3], [10.; 3]), &Options::default()).unwrap();
    let b = prepare(&cuboid([10., 0., 0.], [20., 10., 10.]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -0.7, -0.5), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[a, b],
        &[identity(0, [0.; 3]), identity(1, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
    // The edges at x = 10: 5, 7, 9, 11 of the first box are 4, 6, 8, 10 of the second.
    let uncovered = |l: &Line| -> f64 {
        l.pieces
            .iter()
            .filter(|p| !p.covered)
            .map(|p| p.t[1] - p.t[0])
            .sum()
    };
    for (ea, eb) in [(5, 4), (7, 6), (9, 8), (11, 10)] {
        let once = uncovered(edge_line(&d, 0, ea)) + uncovered(edge_line(&d, 1, eb));
        assert!(
            (once - 1.).abs() < 1e-9,
            "edges {ea}/{eb} drawn {once} times"
        );
    }
}

#[test]
fn a_cone_in_a_front_view_has_exact_outline_rulings_and_edge_on_circles() {
    // A frustum from radius 5 at z = 0 to 10 at z = 20, seen exactly from the front: the
    // rulings run from (+-5, 0) to (+-10, 20) (one along the seam) and each circle is drawn
    // once as the segment it is seen edge-on as.
    let def = prepare(&turned(5., 10., 20.), &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
    let mut rulings: Vec<[f64; 4]> = Vec::new();
    for p in silhouette_pieces(&d) {
        assert_eq!(
            (p.visibility, p.accuracy),
            (Visibility::Visible, CurveAccuracy::Analytic)
        );
        for g in &p.geometry {
            let Seg2::Line { a, b } = *g else {
                panic!("a ruling is a line: {g:?}")
            };
            let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
            rulings.push([a.x, a.y, b.x, b.y]);
        }
    }
    rulings.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(rulings.len(), 2, "{rulings:?}");
    for (r, want) in rulings
        .iter()
        .zip([[-5., 0., -10., 20.], [5., 0., 10., 20.]])
    {
        assert!(
            r.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-9),
            "{rulings:?}"
        );
    }
    for (edge, (y, half)) in [(0, (0., 5.)), (1, (20., 10.))] {
        let drawn: f64 = edge_line(&d, 0, edge)
            .pieces
            .iter()
            .filter(|p| p.visibility == Visibility::Visible && !p.covered)
            .flat_map(|p| p.geometry.iter())
            .map(|g| {
                let (a, b) = (g.point_at(0.), g.point_at(1.));
                assert!(
                    (a.y - y).abs() < 1e-9 && (b.y - y).abs() < 1e-9 && a.x.abs() <= half + 1e-9,
                    "{g:?}"
                );
                (b.x - a.x).abs()
            })
            .sum();
        assert!(
            (drawn - 2. * half).abs() < 1e-6,
            "circle {edge}: {drawn} mm drawn"
        );
    }
}

#[test]
fn a_torus_seen_obliquely_spans_its_outer_diameter() {
    // Across the view (screen x is square to the axis here) the outline of a torus reaches
    // R + r on both sides, whatever the tilt; the traced silhouette reports its deviation.
    let def = prepare(&torus(20., 5.), &Options::default()).unwrap();
    for tilt in [0.3, 1., 3.] {
        let view = View::new(Vec3::new(0., 1., -tilt), Vec3::new(0., 0., 1.)).unwrap();
        let d = hidden_lines(
            std::slice::from_ref(&def),
            &[identity(0, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        assert_eq!(d.stats.uncertain_uncovered, 0, "tilt {tilt}: {:?}", d.stats);
        let mut dev = 0f64;
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for p in pieces(&d).filter(|p| p.visibility == Visibility::Visible && !p.covered) {
            if let CurveAccuracy::Sampled {
                max_sample_deviation_mm,
            } = p.accuracy
            {
                dev = dev.max(max_sample_deviation_mm);
            }
            for g in &p.geometry {
                for s in [0., 0.5, 1.] {
                    let q = g.point_at(s);
                    (lo, hi) = (lo.min(q.x), hi.max(q.x));
                }
            }
        }
        assert!(dev < 1e-3, "tilt {tilt}: deviation {dev}");
        assert!(
            (hi - 25.).abs() < 1e-3 && (lo + 25.).abs() < 1e-3,
            "tilt {tilt}: x from {lo} to {hi}"
        );
    }
}

/// A disc bounded by a rational quadratic circle of radius `r` (control points `pts` with
/// weights 1 and 1/sqrt 2 alternating) whose first three quarters are squeezed into the
/// parameters 0 to 0.009.
fn squeezed_disc(r: f64, pts: [[f64; 2]; 9]) -> Brep {
    disc(
        r,
        pts,
        vec![
            0., 0., 0., 0.003, 0.003, 0.006, 0.006, 0.009, 0.009, 1., 1., 1.,
        ],
    )
}

/// A disc bounded by a rational quadratic spline with control points `pts` (weights 1 and
/// 1/sqrt 2 alternating) and `knots`, starting at (`r`, 0).
fn disc(r: f64, pts: [[f64; 2]; 9], knots: Vec<f64>) -> Brep {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let homogeneous = pts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i % 2 == 1 {
                [p[0] * s, p[1] * s, 0., s]
            } else {
                [p[0], p[1], 0., 1.]
            }
        })
        .collect();
    Brep {
        shells: vec![Shell {
            vertices: vec![[r, 0., 0.]],
            edges: vec![Edge {
                vertices: [0, 0],
                curve: Curve::RationalSpline { knots, homogeneous },
            }],
            faces: vec![Face {
                loops: vec![vec![uses(0, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    }
}

fn circle_points(r: f64) -> [[f64; 2]; 9] {
    [
        [r, 0.],
        [r, r],
        [0., r],
        [-r, r],
        [-r, 0.],
        [-r, -r],
        [0., -r],
        [r, -r],
        [r, 0.],
    ]
}

#[test]
fn a_bent_quarter_in_a_knot_span_narrower_than_rounding_is_drawn() {
    // The second quarter lives in the knot span 0.25 to 0.25 + 2^-50 and bulges to a radius of
    // about 10.3: the edge is not taken for a circle and the bulge is drawn.
    let mut pts = circle_points(10.);
    if let Some(p) = pts.get_mut(3) {
        *p = [-11., 10.];
    }
    let k = 0.25 + det::powi(2f64, -50);
    let def = prepare(
        &disc(
            10.,
            pts,
            vec![0., 0., 0., 0.25, 0.25, k, k, 0.5, 0.5, 1., 1., 1.],
        ),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(
        pieces(&d).all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })),
        "{d:?}"
    );
    let far = pieces(&d)
        .flat_map(|p| p.geometry.iter())
        .flat_map(|g| [g.point_at(0.), g.point_at(1.)])
        .map(V2::len)
        .fold(0., f64::max);
    assert!(far > 10.25, "the bulge reaches {far}");
}

#[test]
fn an_unevenly_parameterised_circle_is_drawn_whole() {
    // The conic arcs must still turn the full 360 degrees.
    let def = prepare(&squeezed_disc(10., circle_points(10.)), &Options::default()).unwrap();
    let view = View::new(Vec3::new(0.2, 0.1, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let mut sweep = 0.;
    for p in pieces(&d) {
        assert_eq!(
            (p.visibility, p.accuracy),
            (Visibility::Visible, CurveAccuracy::Analytic)
        );
        for g in &p.geometry {
            let Seg2::Conic { w, .. } = *g else {
                panic!("a circle is drawn as conic arcs: {g:?}")
            };
            sweep += 2. * det::acos(w);
        }
    }
    assert!(
        (sweep - std::f64::consts::TAU).abs() < 1e-9,
        "the arcs turn {sweep} rad"
    );
}

#[test]
fn a_spline_off_its_circle_in_a_narrow_knot_span_is_not_taken_for_one() {
    // Moving one control point of the squeezed circle bends the span 0.003 to 0.006 off the
    // circle by about 0.3 mm: the edge is drawn as sampled chords, not exact arcs.
    let mut pts = circle_points(10.);
    if let Some(p) = pts.get_mut(3) {
        *p = [-11., 10.];
    }
    let def = prepare(&squeezed_disc(10., pts), &Options::default()).unwrap();
    let view = View::new(Vec3::new(0.2, 0.1, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(
        pieces(&d).all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })),
        "{d:?}"
    );
}

/// A cone frustum about a vertical axis through `o`: radius `r0` at the frame's origin and
/// slope `k`, between the heights `h`.
fn frustum(o: [f64; 3], r0: f64, k: f64, h: [f64; 2]) -> Shell {
    let tau = std::f64::consts::TAU;
    let at = |z: f64| [o[0] + r0 + k * z, o[1], o[2] + z];
    let ring = |z: f64, v: u32| circle([o[0], o[1], o[2] + z], r0 + k * z, v);
    let edges = vec![
        ring(h[0], 0),
        ring(h[1], 1),
        Edge {
            vertices: [0, 1],
            curve: Curve::Line {
                start: at(h[0]),
                end: at(h[1]),
            },
        },
    ];
    let plane = |z: f64, flip: f64| Surface::Plane {
        origin: [o[0], o[1], o[2] + z],
        u_axis: [1., 0., 0.],
        v_axis: [0., flip, 0.],
    };
    let faces = vec![
        Face {
            loops: vec![vec![
                uses(0, true),
                uses(2, true),
                uses(1, false),
                uses(2, false),
            ]],
            surface: Surface::Cone {
                frame: frame_at(o),
                radius_at_origin: r0,
                half_angle: det::atan(k),
                angle: [0., tau],
                height: h,
            },
            forward: true,
        },
        Face {
            loops: vec![vec![uses(0, false)]],
            surface: plane(h[0], -1.),
            forward: true,
        },
        Face {
            loops: vec![vec![uses(1, true)]],
            surface: plane(h[1], 1.),
            forward: true,
        },
    ];
    Shell {
        vertices: vec![at(h[0]), at(h[1])],
        edges,
        faces,
    }
}

#[test]
fn nearly_coaxial_cones_far_out_keep_their_own_silhouettes() {
    // Two frusta of slope 0.25 whose axes are slightly apart, far out: recognition may take
    // them for one cone, but each is drawn with its own outline. Small ones 0.005 mm apart
    // 1e7 mm out, and 1 km ones 0.4 mm apart 1e9 mm out.
    for (x, r, gap) in [(1e7, 5., 0.005), (1e9, 1e6, 0.4)] {
        let shells = vec![
            frustum([x, 0., 0.], r, 0.25, [0., 10.]),
            frustum([x + gap, 0., 0.], r, 0.25, [20., 30.]),
        ];
        check_two_cone_outlines(&Brep { shells });
    }
}

/// A sector `a` (radians) of a cone about a vertical axis through `o`, radius `r0` at the
/// frame's origin and slope `k`, between the heights `h`: one face, no caps.
fn cone_sector(o: [f64; 3], r0: f64, k: f64, h: [f64; 2], a: [f64; 2]) -> Shell {
    let at = |z: f64, t: f64| {
        [
            o[0] + (r0 + k * z) * det::cos(t),
            o[1] + (r0 + k * z) * det::sin(t),
            o[2] + z,
        ]
    };
    let arc = |z: f64, v: u32, w: u32| Edge {
        vertices: [v, w],
        curve: Curve::CircleArc {
            frame: frame_at([o[0], o[1], o[2] + z]),
            radius: r0 + k * z,
            angle: a,
        },
    };
    let ruling = |t: f64, v: u32, w: u32| Edge {
        vertices: [v, w],
        curve: Curve::Line {
            start: at(h[0], t),
            end: at(h[1], t),
        },
    };
    let edges = vec![
        arc(h[0], 0, 1),
        ruling(a[1], 1, 2),
        arc(h[1], 3, 2),
        ruling(a[0], 0, 3),
    ];
    let face = Face {
        loops: vec![vec![
            uses(0, true),
            uses(1, true),
            uses(2, false),
            uses(3, false),
        ]],
        surface: Surface::Cone {
            frame: frame_at(o),
            radius_at_origin: r0,
            half_angle: det::atan(k),
            angle: a,
            height: h,
        },
        forward: true,
    };
    Shell {
        vertices: vec![
            at(h[0], a[0]),
            at(h[0], a[1]),
            at(h[1], a[1]),
            at(h[1], a[0]),
        ],
        edges,
        faces: vec![face],
    }
}

#[test]
fn nearly_coincident_cone_sectors_both_draw_their_outline() {
    // Two sectors (0 to 0.02 rad) of 1 m cones of slope 0.25, 1e9 mm out, axes 3e-6 mm apart,
    // seen along the tangent at 0.01 rad: recognition takes them for one cone, but a ray along
    // one's ruling would cross the other, so each keeps its own outline, visible over its
    // whole height.
    let x = 1e9;
    let shells = vec![
        cone_sector([x, 0., 0.], 1000., 0.25, [0., 1000.], [0., 0.02]),
        cone_sector([x + 3e-6, 0., 0.], 1000., 0.25, [2000., 3000.], [0., 0.02]),
    ];
    let def = prepare(&Brep { shells }, &Options::default()).unwrap();
    let view = View::new(
        Vec3::new(-(det::sin(0.01f64)), det::cos(0.01f64), 0.),
        Vec3::new(0., 0., 1.),
    )
    .unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for (z0, z1) in [(0., 1000.), (2000., 3000.)] {
        let drawn: f64 = silhouette_pieces(&d)
            .iter()
            .filter(|p| p.visibility == Visibility::Visible && !p.covered)
            .flat_map(|p| p.geometry.iter())
            .map(|g| {
                let (a, b) = (
                    g.point_at(0.).y.clamp(z0, z1),
                    g.point_at(1.).y.clamp(z0, z1),
                );
                (b - a).abs()
            })
            .sum();
        assert!(
            (drawn - (z1 - z0)).abs() < 1e-3,
            "z {z0}..{z1}: {drawn} mm of ruling drawn"
        );
    }
}

/// A spherical cap of radius `r` about `c`: the latitudes from `lat` up to the pole, bounded by
/// one circle through the vertex `v` at longitude 0.
fn cap(c: [f64; 3], r: f64, lat: f64, edge: Curve, v: [f64; 3]) -> Shell {
    let (tau, half) = (std::f64::consts::TAU, std::f64::consts::FRAC_PI_2);
    let face = Face {
        loops: vec![vec![uses(0, true)]],
        surface: Surface::Sphere {
            frame: frame_at(c),
            radius: r,
            longitude: [0., tau],
            latitude: [lat, half],
        },
        forward: true,
    };
    Shell {
        vertices: vec![v],
        edges: vec![Edge {
            vertices: [0, 0],
            curve: edge,
        }],
        faces: vec![face],
    }
}

#[test]
fn spherical_caps_through_one_circle_keep_their_own_outlines() {
    // Two caps of radius 1000 whose centres are 5e-7 mm apart along the axis, both bounded by
    // the same circle: recognition takes them for one sphere, the boundary lies on both, but
    // inside they differ, so each draws its own outline.
    let (r, z): (f64, f64) = (1000., 600.);
    let ring = (r * r - z * z).sqrt();
    let edge = || Curve::CircleArc {
        frame: frame_at([0., 0., z]),
        radius: ring,
        angle: [0., std::f64::consts::TAU],
    };
    let dz = 5e-7;
    let lat = |zc: f64| det::asin((z - zc) / r);
    let shells = vec![
        cap([0.; 3], r, lat(0.), edge(), [ring, 0., z]),
        cap(
            [0., 0., dz],
            (ring * ring + det::powi(z - dz, 2)).sqrt(),
            lat(dz),
            edge(),
            [ring, 0., z],
        ),
    ];
    let def = prepare(&Brep { shells }, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    // Above the ring the outline is a half circle of about pi * 1000 * 0.41 mm on each side.
    let drawn: f64 = silhouette_pieces(&d)
        .iter()
        .filter(|p| p.visibility == Visibility::Visible && !p.covered)
        .flat_map(|p| p.geometry.iter())
        .map(|g| {
            (0..32)
                .map(|k| {
                    g.point_at(k as f64 / 32.)
                        .dist(g.point_at((k + 1) as f64 / 32.))
                })
                .sum::<f64>()
        })
        .sum();
    let arc = 2. * r * (std::f64::consts::FRAC_PI_2 - det::asin(z / r));
    assert!(
        drawn > 0.99 * arc,
        "{drawn} mm of outline drawn of about {arc}"
    );
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
}

/// The lateral face of a cone with its apex at the origin, slope 0.25, between the heights
/// `h`, its axis turned by `tilt` about Y from +Z.
fn tilted_cone(tilt: f64, h: [f64; 2]) -> Shell {
    let (x, y, z) = (
        Vec3::new(det::cos(tilt), 0., -det::sin(tilt)),
        Vec3::new(0., 1., 0.),
        Vec3::new(det::sin(tilt), 0., det::cos(tilt)),
    );
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let frame = |o: Vec3| k::Frame {
        origin: arr(o),
        x_axis: arr(x),
        y_axis: arr(y),
    };
    let at = |hh: f64| x * (0.25 * hh) + z * hh;
    let ring = |hh: f64, v: u32| Edge {
        vertices: [v, v],
        curve: Curve::CircleArc {
            frame: frame(z * hh),
            radius: 0.25 * hh,
            angle: [0., std::f64::consts::TAU],
        },
    };
    let seam = Edge {
        vertices: [0, 1],
        curve: Curve::Line {
            start: arr(at(h[0])),
            end: arr(at(h[1])),
        },
    };
    let face = Face {
        loops: vec![vec![
            uses(0, true),
            uses(2, true),
            uses(1, false),
            uses(2, false),
        ]],
        surface: Surface::Cone {
            frame: frame(Vec3::new(0., 0., 0.)),
            radius_at_origin: 0.,
            half_angle: det::atan(0.25f64),
            angle: [0., std::f64::consts::TAU],
            height: h,
        },
        forward: true,
    };
    Shell {
        vertices: vec![arr(at(h[0])), arr(at(h[1]))],
        edges: vec![ring(h[0], 0), ring(h[1], 1), seam],
        faces: vec![face],
    }
}

#[test]
fn cones_with_slightly_turned_axes_keep_their_own_outlines() {
    // One apex, axes 3e-7 rad apart, heights 1000 to 3000 and 6000 to 8000: each frustum draws
    // both rulings of its own outline.
    let shells = vec![
        tilted_cone(0., [1000., 3000.]),
        tilted_cone(3e-7, [6000., 8000.]),
    ];
    let def = prepare(&Brep { shells }, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for (z0, z1) in [(1000., 3000.), (6000., 8000.)] {
        let drawn: f64 = silhouette_pieces(&d)
            .iter()
            .filter(|p| p.visibility == Visibility::Visible && !p.covered)
            .flat_map(|p| p.geometry.iter())
            .filter(|g| g.point_at(0.5).y > z0 && g.point_at(0.5).y < z1)
            .map(|g| g.point_at(0.).dist(g.point_at(1.)))
            .sum();
        let ruling = (z1 - z0) * (1f64 + 0.0625).sqrt();
        assert!(
            (drawn - 2. * ruling).abs() < 1e-3 * ruling,
            "z {z0}..{z1}: {drawn} mm of rulings drawn, want {}",
            2. * ruling
        );
    }
}

#[test]
fn a_high_degree_spline_through_points_of_a_circle_is_not_taken_for_one() {
    // A closed degree-16 Bezier through 17 points of a circle of radius 10 at t = j / 16, at
    // unevenly spaced angles: on the circle at every t = j / 16 (where a check with evenly
    // spaced samples would look), off it between them, so it is drawn as chords.
    let n = 16usize;
    let ts: Vec<f64> = (0..=n).map(|j| j as f64 / n as f64).collect();
    let binom = |k: usize| (0..k).fold(1f64, |acc, i| acc * (n - i) as f64 / (i + 1) as f64);
    // Solve the Bernstein collocation system for x and y by Gaussian elimination.
    let mut rows: Vec<Vec<f64>> = ts
        .iter()
        .enumerate()
        .map(|(j, t)| {
            let a = std::f64::consts::TAU * j as f64 / n as f64
                + 0.2 * det::sin(std::f64::consts::TAU * 3. * j as f64 / n as f64);
            let mut row: Vec<f64> = (0..=n)
                .map(|i| binom(i) * det::powi(*t, i as i32) * det::powi(1. - t, (n - i) as i32))
                .collect();
            row.extend([10. * det::cos(a), 10. * det::sin(a)]);
            row
        })
        .collect();
    for col in 0..=n {
        let pivot = (col..=n)
            .max_by(|a, b| rows[*a][col].abs().total_cmp(&rows[*b][col].abs()))
            .unwrap();
        rows.swap(col, pivot);
        for r in 0..=n {
            if r != col {
                let f = rows[r][col] / rows[col][col];
                let src = rows[col].clone();
                for (x, s) in rows[r].iter_mut().zip(src) {
                    *x -= f * s;
                }
            }
        }
    }
    let points: Vec<[f64; 3]> = (0..=n)
        .map(|i| [rows[i][n + 1] / rows[i][i], rows[i][n + 2] / rows[i][i], 0.])
        .collect();
    let knots: Vec<f64> = std::iter::repeat_n(0., n + 1)
        .chain(std::iter::repeat_n(1., n + 1))
        .collect();
    let start = points[0];
    let disc = Brep {
        shells: vec![Shell {
            vertices: vec![start],
            edges: vec![Edge {
                vertices: [0, 0],
                curve: Curve::Spline { knots, points },
            }],
            faces: vec![Face {
                loops: vec![vec![uses(0, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    };
    let def = prepare(&disc, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0.2, 0.1, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(
        pieces(&d).all(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })),
        "{:?}",
        pieces(&d).map(|p| p.accuracy).collect::<Vec<_>>()
    );
}

fn check_two_cone_outlines(body: &Brep) {
    let def = prepare(body, &Options::default()).unwrap();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    for (z0, z1) in [(0., 10.), (20., 30.)] {
        let rulings = silhouette_pieces(&d)
            .iter()
            .filter(|p| p.visibility == Visibility::Visible && !p.covered)
            .flat_map(|p| p.geometry.iter())
            .filter(|g| {
                let (a, b) = (g.point_at(0.), g.point_at(1.));
                (a.y.min(b.y) - z0).abs() < 1e-6 && (a.y.max(b.y) - z1).abs() < 1e-6
            })
            .count();
        assert_eq!(rulings, 2, "z {z0}..{z1}: {:?}", silhouette_pieces(&d));
    }
}

#[test]
fn the_shadow_index_finds_each_nearby_box_once() {
    // 40 000 boxes 1 mm wide every 20 mm: a query near one finds it and no far one.
    let mut list = Vec::new();
    for i in 0..200 {
        for j in 0..200 {
            let (x, y) = (20. * i as f64, 20. * j as f64);
            list.push(Shadow {
                lo: [x, y],
                hi: [x + 1., y + 1.],
                near: 0.,
            });
        }
    }
    let index = ShadowIndex::new(list).unwrap();
    let mut near = Vec::new();
    index.query([400.5, 600.5], [400.6, 600.6], &mut near);
    let faces: Vec<usize> = near
        .iter()
        .copied()
        .filter(|k| {
            index.list.get(*k).is_some_and(|sh| {
                sh.lo[0] <= 400.6 && sh.hi[0] >= 400.5 && sh.lo[1] <= 600.6 && sh.hi[1] >= 600.5
            })
        })
        .collect();
    assert_eq!(faces, vec![20 * 200 + 30]);
    assert!(near.len() <= 9, "{} candidates", near.len());
    index.query([-50., -50.], [-40., -40.], &mut near);
    assert!(near.is_empty());
}

#[test]
fn a_plane_through_three_points_draws_as_a_plane() {
    // The box with every face stored as the plane through three of its points draws the same
    // bits as the box with axis-stored planes.
    let o = Options::default();
    let mut through = cuboid([0.; 3], [1.; 3]);
    for f in &mut through.shells[0].faces {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = f.surface
        else {
            panic!("a box face is a plane")
        };
        let at = |a: [f64; 3]| [origin[0] + a[0], origin[1] + a[1], origin[2] + a[2]];
        f.surface = Surface::PlaneThrough {
            origin,
            u_point: at(u_axis),
            v_point: at(v_axis),
        };
    }
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    let draw = |b: &Brep| {
        let mut d = hidden_lines(
            &[prepare(b, &o).unwrap()],
            &[identity(0, [0.; 3])],
            &view,
            &o,
            &never,
        )
        .unwrap();
        d.stats.phase_ms = [0.; 4];
        format!("{d:?}")
    };
    assert!(draw(&through) == draw(&cuboid([0.; 3], [1.; 3])));
}

/// The edges whose every piece is hidden, in a box drawn from the isometric view.
fn hidden_box_edges(b: &Brep) -> Vec<usize> {
    let def = prepare(b, &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let mut hidden = Vec::new();
    for l in &d.lines {
        let Source::Edge { edge, .. } = l.source else {
            panic!("a box has no silhouettes")
        };
        let states: Vec<_> = l.pieces.iter().map(|p| p.visibility).collect();
        assert!(
            states.windows(2).all(|w| w[0] == w[1]),
            "edge {edge} is split: {states:?}"
        );
        if states[0] == Visibility::Hidden {
            hidden.push(edge);
        }
    }
    hidden.sort_unstable();
    hidden
}

#[test]
fn a_plane_record_off_its_edges_by_rounding_still_hides() {
    // The top face's plane stands one rounding (a 1 mm cube) or 1e-11 (a 100 mm cube) above
    // its edges. Its box must still let the rays from the back edges reach it.
    for (size, off) in [(1., 2.2e-16), (100., 1e-11), (1., -2.2e-16)] {
        let mut b = cuboid([0.; 3], [size; 3]);
        let Surface::Plane { origin, .. } = &mut b.shells[0].faces[1].surface else {
            panic!("the top face is a plane")
        };
        assert_eq!(origin[2], size);
        origin[2] += off;
        assert_ne!(origin[2], size, "the offset must change the record");
        assert_eq!(
            hidden_box_edges(&b),
            vec![0, 4, 8],
            "size {size}, offset {off}"
        );
    }
    // A 0.001 mm cube modelled 1e7 mm out, its top plane one step (1.9e-9 mm) above its edges:
    // more than 1e-6 of the face, so the padding must also grow with the coordinates.
    let (c, size) = (1e7, 0.001);
    let mut b = cuboid([c; 3], [c + size; 3]);
    let Surface::Plane { origin, .. } = &mut b.shells[0].faces[1].surface else {
        panic!("the top face is a plane")
    };
    origin[2] = f64::from_bits(origin[2].to_bits() + 1);
    assert!(origin[2] - (c + size) > 1e-9);
    assert_eq!(hidden_box_edges(&b), vec![0, 4, 8], "a tiny cube far out");
}

/// A plate of `n` by `n` holes of radius `r` at `pitch`, `h` thick: the faces of `cuboid`, a
/// circle per hole in the top and bottom faces, and a cylinder face (seam at angle 0) per hole.
fn holed_plate(n: usize, pitch: f64, r: f64, h: f64) -> Brep {
    let tau = std::f64::consts::TAU;
    let size = n as f64 * pitch;
    let mut b = cuboid([0.; 3], [size, size, h]);
    let shell = &mut b.shells[0];
    for i in 0..n {
        for j in 0..n {
            let (cx, cy) = ((i as f64 + 0.5) * pitch, (j as f64 + 0.5) * pitch);
            let v = shell.vertices.len() as u32;
            shell.vertices.push([cx + r, cy, 0.]);
            shell.vertices.push([cx + r, cy, h]);
            let e = shell.edges.len() as u32;
            shell.edges.push(circle([cx, cy, 0.], r, v));
            shell.edges.push(circle([cx, cy, h], r, v + 1));
            shell.edges.push(Edge {
                vertices: [v, v + 1],
                curve: Curve::Line {
                    start: [cx + r, cy, 0.],
                    end: [cx + r, cy, h],
                },
            });
            // Holes run clockwise seen from outside: the bottom face looks down, the top up.
            shell.faces[0].loops.push(vec![uses(e, true)]);
            shell.faces[1].loops.push(vec![uses(e + 1, false)]);
            shell.faces.push(Face {
                loops: vec![vec![
                    uses(e, true),
                    uses(e + 2, true),
                    uses(e + 1, false),
                    uses(e + 2, false),
                ]],
                surface: Surface::Cylinder {
                    frame: frame_at([cx, cy, 0.]),
                    radius: r,
                    angle: [0., tau],
                    height: [0., h],
                },
                forward: false,
            });
        }
    }
    b
}

/// A block on the XY plane with a blind hole of radius `r` from its top down to z = `floor`.
fn blind_hole_block(size: [f64; 3], at: [f64; 2], r: f64, floor: f64) -> Brep {
    let mut b = cuboid([0.; 3], size);
    let shell = &mut b.shells[0];
    let ([cx, cy], h) = (at, size[2]);
    let v = shell.vertices.len() as u32;
    shell.vertices.push([cx + r, cy, floor]);
    shell.vertices.push([cx + r, cy, h]);
    let e = shell.edges.len() as u32;
    shell.edges.push(circle([cx, cy, floor], r, v));
    shell.edges.push(circle([cx, cy, h], r, v + 1));
    shell.edges.push(Edge {
        vertices: [v, v + 1],
        curve: Curve::Line {
            start: [cx + r, cy, floor],
            end: [cx + r, cy, h],
        },
    });
    shell.faces[1].loops.push(vec![uses(e + 1, false)]);
    // The floor faces up, out of the material.
    shell.faces.push(Face {
        loops: vec![vec![uses(e, true)]],
        surface: Surface::Plane {
            origin: [cx, cy, floor],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        },
        forward: true,
    });
    shell.faces.push(Face {
        loops: vec![vec![
            uses(e, true),
            uses(e + 2, true),
            uses(e + 1, false),
            uses(e + 2, false),
        ]],
        surface: Surface::Cylinder {
            frame: frame_at([cx, cy, floor]),
            radius: r,
            angle: [0., std::f64::consts::TAU],
            height: [0., h - floor],
        },
        forward: false,
    });
    b
}

/// The distance between the two farthest ends of the drawn pieces of a straight line.
fn drawn_reach(line: &Line) -> f64 {
    let ends: Vec<_> = line
        .pieces
        .iter()
        .filter(|p| !p.covered)
        .flat_map(|p| p.geometry.iter())
        .flat_map(|g| [g.point_at(0.), g.point_at(1.)])
        .collect();
    let mut reach = 0f64;
    for a in &ends {
        for b in &ends {
            reach = reach.max(det::hypot(a.x - b.x, a.y - b.y));
        }
    }
    reach
}

#[test]
fn the_flat_bottom_of_a_blind_hole_is_hidden_in_the_front_and_side_views() {
    let up = Vec3::new(0., 0., 1.);
    for (size, at, floor) in [
        ([40., 30., 20.], [20., 15.], 8.),
        ([40., 30., 20.], [13.7, 11.3], 5.1),
        ([15.5, 15.5, 20.], [7.75, 7.75], 10.),
    ] {
        let def = prepare(&blind_hole_block(size, at, 7.5, floor), &Options::default()).unwrap();
        for (d, offset) in [
            (Vec3::new(0., 1., 0.), [0.; 3]),
            (Vec3::new(0., 1., 0.), [12345.6, -9876.5, 3456.7]),
            (Vec3::new(0., -1., 0.), [0.; 3]),
            (Vec3::new(1., 0., 0.), [0.; 3]),
            (Vec3::new(-1., 0., 0.), [0.; 3]),
            (Vec3::new(0.6, 0.8, 0.), [0.; 3]),
            (Vec3::new(0.6, 0.8, 0.), [-7654.3, 8765.4, 23456.7]),
            (Vec3::new(-0.28, 0.96, 0.), [0.; 3]),
        ] {
            let view = View::new(d, up).unwrap();
            let drawing = hidden_lines(
                std::slice::from_ref(&def),
                &[identity(0, offset)],
                &view,
                &Options::default(),
                &never,
            )
            .unwrap();
            let bottom = edge_line(&drawing, 0, 12);
            assert!(
                bottom
                    .pieces
                    .iter()
                    .all(|p| p.visibility == Visibility::Hidden),
                "{size:?} {at:?} seen along {d:?}: {:?}",
                bottom.pieces
            );
            let drawn: f64 = bottom
                .pieces
                .iter()
                .filter(|p| !p.covered)
                .flat_map(|p| p.geometry.iter())
                .map(|g| (g.point_at(0.).x - g.point_at(1.).x).abs())
                .sum();
            assert!(
                (drawn - 15.).abs() < 1e-6,
                "{size:?} {at:?} seen along {d:?}: {drawn} mm drawn of a 15 mm floor"
            );
            let reach = drawn_reach(bottom);
            assert!(
                (reach - 15.).abs() < 1e-6,
                "{size:?} {at:?} seen along {d:?}: the floor reaches over {reach} mm, not 15"
            );
        }
    }
}

/// Turned in the view's plane and far from another block, the floor still folds onto one line: its
/// directions come from the rotation alone, which the translation cannot round.
#[test]
fn a_far_turned_blind_holes_flat_bottom_is_drawn_once() {
    let block = blind_hole_block([40., 30., 20.], [20., 15.], 7.5, 8.);
    let def = prepare(&block, &Options::default()).unwrap();
    // A turn (0.6, 0.8) about Z, then one (0.8, 0.6) about Y, which the view looks along.
    let far = |sign: f64| Placement {
        body: 0,
        rotation: [
            Vec3::new(0.48, 0.8, -0.36),
            Vec3::new(-0.64, 0.6, 0.48),
            Vec3::new(0.6, 0., 0.8),
        ],
        translation: Vec3::new(234567.8, 5., -345678.9) * sign,
    };
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let drawing = hidden_lines(
        std::slice::from_ref(&def),
        &[far(1.), far(-1.)],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let bottom = edge_line(&drawing, 0, 12);
    let drawn: f64 = bottom
        .pieces
        .iter()
        .filter(|p| !p.covered)
        .flat_map(|p| p.geometry.iter())
        .map(|g| {
            let (a, b) = (g.point_at(0.), g.point_at(1.));
            det::hypot(a.x - b.x, a.y - b.y)
        })
        .sum();
    assert!(
        (drawn - 15.).abs() < 1e-6,
        "{drawn} mm drawn of a 15 mm floor: {:?}",
        bottom.pieces
    );
    let reach = drawn_reach(bottom);
    assert!(
        (reach - 15.).abs() < 1e-6,
        "the floor reaches over {reach} mm, not 15"
    );
}

/// Tilted 1e-9 off edge-on the floor is no longer exactly a folded line: it may be drawn twice,
/// but none of its length may go missing.
#[test]
fn a_blind_holes_flat_bottom_seen_a_hair_off_edge_on_loses_no_length() {
    let block = blind_hole_block([40., 30., 20.], [20., 15.], 7.5, 8.);
    let def = prepare(&block, &Options::default()).unwrap();
    for tilt in [1e-9, -1e-9] {
        let view = View::new(Vec3::new(0., 1., tilt), Vec3::new(0., 0., 1.)).unwrap();
        let drawing = hidden_lines(
            std::slice::from_ref(&def),
            &[identity(0, [0.; 3])],
            &view,
            &Options::default(),
            &never,
        )
        .unwrap();
        let drawn: f64 = edge_line(&drawing, 0, 12)
            .pieces
            .iter()
            .filter(|p| !p.covered)
            .flat_map(|p| p.geometry.iter())
            .map(|g| (g.point_at(0.).x - g.point_at(1.).x).abs())
            .sum();
        assert!(
            drawn > 15. - 1e-6,
            "tilt {tilt}: {drawn} mm drawn of a 15 mm floor"
        );
    }
}

#[test]
fn trim_samples_and_scene_extents_beyond_their_limits_are_refused() {
    for trim_samples in [0, MAX_TRIM_SAMPLES + 1] {
        assert!(matches!(
            prepare(
                &cuboid([0.; 3], [1.; 3]),
                &Options {
                    trim_samples,
                    ..Options::default()
                }
            ),
            Err(HlrError::Invalid(_))
        ));
    }
    // Placements far apart once made the scene's size infinite and every piece visible.
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let defs = [def];
    for far in [1e200, 2e12, -2e12] {
        let scene = [identity(0, [0.; 3]), identity(0, [far, 0., 0.])];
        assert!(
            matches!(
                hidden_lines(&defs, &scene, &view, &Options::default(), &never),
                Err(HlrError::Invalid("scene extent"))
            ),
            "{far}"
        );
    }
    let scene = [identity(0, [0.; 3]), identity(0, [1e11, 0., 0.])];
    assert!(hidden_lines(&defs, &scene, &view, &Options::default(), &never).is_ok());
}

#[test]
fn surface_groups_match_comparing_every_pair_and_preparing_can_be_cancelled() {
    // Many holes of one radius, one a hair larger, a torus and a sphere in halves.
    let mut b = holed_plate(4, 10., 3., 2.);
    let wider = holed_plate(1, 10., 3. * (1. + 5e-10), 2.);
    for s in [
        wider.shells[0].clone(),
        torus(5., 1.5).shells[0].clone(),
        sphere(4.).shells[0].clone(),
    ] {
        b.shells.push(s);
    }
    let def = prepare(&b, &Options::default()).unwrap();
    for (i, f) in def.faces.iter().enumerate() {
        let every: Vec<usize> = def
            .faces
            .iter()
            .enumerate()
            .filter(|(j, g)| *j == i || same_analytic(&f.analytic, &g.analytic, 1e-9))
            .map(|(j, _)| j)
            .collect();
        assert_eq!(f.group, every, "face {i}");
    }
    // The wider hole joins the first hole (same axis); the torus and sphere halves pair up.
    assert_eq!(def.faces.iter().filter(|f| f.group.len() == 2).count(), 6);
    assert!(matches!(
        prepare_cancellable(&b, &Options::default(), &|| true),
        Err(HlrError::Cancelled)
    ));
}

/// A prepared body's heap estimate counts its trims' boundaries, which grow with its holes,
/// not with its size: sixteen holes hold more than four times what four do, and a box far less.
#[test]
fn a_prepared_bodys_heap_grows_with_its_trims() {
    let bytes = |b: &Brep| prepare(b, &Options::default()).unwrap().heap_bytes();
    let (box_, four, sixteen) = (
        bytes(&cuboid([0.; 3], [40., 40., 2.])),
        bytes(&holed_plate(2, 10., 3., 2.)),
        bytes(&holed_plate(4, 10., 3., 2.)),
    );
    assert!(box_ * 10 < four, "{box_} {four}");
    assert!(sixteen > 3 * four, "{four} {sixteen}");
    // Each hole's two rims are sampled at `trim_samples` chords at least, in space and in the chart.
    let rims = 2 * 16 * Options::default().trim_samples;
    assert!(sixteen >= rims * size_of::<(Vec3, Vec3)>(), "{sixteen}");
}

/// A prepared body's heap estimate counts what its curves and surfaces own, not only its trims
/// (SolidCraft #26295's review): a spline edge's control points and Bézier pieces, and a spline
/// patch's net and sample grid, on top of the trims and the entries.
#[test]
fn a_prepared_bodys_heap_counts_its_curves_and_surfaces() {
    let n = 1000;
    let points: Vec<[f64; 4]> = (0..n).map(|i| [i as f64, (i % 7) as f64, 0., 1.]).collect();
    let mut knots = vec![0.; 4];
    knots.extend((1..n - 3).map(|i| i as f64));
    knots.extend([(n - 3) as f64; 4]);
    let spline = C3::Spline {
        degree: 3,
        pieces: spline::pieces(&knots, &points),
        knots,
        points,
    };
    let C3::Spline { pieces, .. } = &spline else {
        unreachable!()
    };
    assert!(!pieces.is_empty());
    assert!(
        spline.heap_bytes() >= n * size_of::<[f64; 4]>() + pieces.len() * 4 * size_of::<[f64; 4]>()
    );
    let def = prepare(&twisted_patch(), &Options::default()).unwrap();
    let face = &def.faces[0];
    let surface = face.surface.heap_bytes();
    assert!(matches!(face.surface, S3::Nurbs(_)) && surface > 0);
    assert!(def.heap_bytes() >= face.trim.heap_bytes() + surface);
}

/// A perforated plate's prepared body holds each point of its boundary in the chart about once
/// (SolidCraft B27: a plate of 1 mm holes at a 2 mm pitch took about 2 MB of memory a hole to
/// draw). Each hole's two rims are sampled at 16 breaks of `trim_samples` points in the chart of
/// the plate's top or bottom. A chart segment is one point (16 bytes) and about one entry in the
/// parity index (8): about 24 bytes and some for the vertical crossings. Holding it as a pair of
/// points (32), once more as a shifted copy in the index (32 and the list's slack) and its bucket
/// entries took about 100. The bound sits between.
#[test]
fn a_perforated_plates_prepared_body_holds_each_chart_point_about_once() {
    let def = prepare(&holed_plate(5, 2., 0.5, 1.), &Options::default()).unwrap();
    let segments: usize = def.faces.iter().map(|f| f.trim.segment_count()).sum();
    // 25 holes, each with a rim in the top's chart and one in the bottom's.
    let rims = 25 * 2 * 16 * Options::default().trim_samples;
    assert!(segments >= rims, "{segments}");
    let bytes = def.heap_bytes();
    assert!(
        bytes < 48 * segments,
        "{bytes} bytes for {segments} chart segments"
    );
}

/// A straight edge is one segment in the chart and one chord in space, not `trim_samples` of each,
/// and so is a cylinder's rim on its side, straight in the side's chart; the points along it a
/// silhouette search starts from are still every sample's, on the boundary. Circles on a plate
/// keep their chords.
#[test]
fn a_straight_edge_is_one_segment_and_one_chord() {
    let n = Options::default().trim_samples;
    let def = prepare(&cuboid([0., 0., 0.], [10., 6., 3.]), &Options::default()).unwrap();
    for face in &def.faces {
        let trim = &face.trim;
        // Each edge's two ends, and a joint of no length where one edge ends and the next starts.
        assert_eq!(
            (trim.segment_count(), trim.boundary_chords().count()),
            (8, 4)
        );
        let starts = trim.chord_starts();
        assert_eq!(starts.len(), 4 * n);
        assert!(starts.iter().all(|p| trim.near(*p, 1e-9)));
    }
    assert!(def.heap_bytes() < 64 << 10, "{}", def.heap_bytes());
    let tube = prepare(&cylinder(5., 20.), &Options::default()).unwrap();
    let side = tube
        .faces
        .iter()
        .find(|f| !matches!(f.surface, S3::Plane { .. }))
        .unwrap();
    assert!(
        side.trim.segment_count() < 16,
        "{}",
        side.trim.segment_count()
    );
    let plate = prepare(&holed_plate(4, 10., 3., 2.), &Options::default()).unwrap();
    // The plate's circles are kept as themselves, not as thousands of chords.
    let top = &plate.faces[1].trim;
    assert!(
        top.boundary_chords().count() < 100,
        "{}",
        top.boundary_chords().count()
    );
}

/// A circular edge is measured on the circle: the distance from a point to a tube's boundary (its
/// two rims and its seam) is the least of the rims' own and the seam's, not a chord's.
#[test]
fn a_circular_edge_is_measured_on_the_circle() {
    let (r, h) = (5., 20.);
    let def = prepare(&cylinder(r, h), &Options::default()).unwrap();
    let side = &def.faces[0].trim;
    // A prepared body is centred on its box: the tube's axis runs through the box's middle.
    let c = (side.lo + side.hi) * 0.5;
    let (z0, z1) = (side.lo.z, side.hi.z);
    assert!(((z1 - z0) - h).abs() < 1e-9);
    let rim = |p: Vec3, z: f64| {
        let radial = ((p.x - c.x) * (p.x - c.x) + (p.y - c.y) * (p.y - c.y)).sqrt();
        ((radial - r) * (radial - r) + (p.z - z) * (p.z - z)).sqrt()
    };
    let seam =
        |p: Vec3| p.dist_to_segment(Vec3::new(c.x + r, c.y, z0), Vec3::new(c.x + r, c.y, z1));
    for offset in [
        Vec3::new(0., 0., 0.),
        Vec3::new(0., 0., -7.),
        Vec3::new(-2., 1., -10.),
        Vec3::new(-5.000001, 0., -10.),
        Vec3::new(-3., 4.5, -12.),
        Vec3::new(0.3, -9., 11.),
    ] {
        let p = c + offset;
        let want = rim(p, z0).min(rim(p, z1)).min(seam(p));
        let d = side.distance(p);
        assert!(
            (d - want).abs() <= 1e-12 * (1. + want),
            "{p:?}: {d} against {want}"
        );
    }
    assert!(
        side.boundary_chords().count() < 8,
        "{}",
        side.boundary_chords().count()
    );
}

#[test]
fn the_chord_grid_finds_what_a_scan_of_every_chord_finds() {
    // The plate's top face: 16 circles and a square, thousands of chords.
    let def = prepare(&holed_plate(4, 10., 3., 2.), &Options::default()).unwrap();
    let trim = &def.faces[1].trim;
    // Its circles are kept as themselves, in pieces on the grid.
    assert!(trim.boundary_chords().count() < 100);
    let (lo, hi) = (trim.lo, trim.hi);
    let mut checked = [0usize; 2];
    for i in 0..=60 {
        for j in 0..=60 {
            let p = Vec3::new(
                lo.x + (hi.x - lo.x) * i as f64 / 60.,
                lo.y + (hi.y - lo.y) * j as f64 / 60.,
                lo.z + 1e-9 * (i % 3) as f64,
            );
            for tol in [1e-12, 1e-6, 0.01, 0.3, 2., 50.] {
                let scan = trim.distance(p) <= tol;
                assert_eq!(trim.near(p, tol), scan, "point {p:?}, tol {tol}");
                checked[usize::from(scan)] += 1;
            }
        }
    }
    assert!(checked[0] > 1000 && checked[1] > 1000, "{checked:?}");
}

#[test]
fn every_hole_of_a_plate_hides_the_same_part_of_its_bottom_circle() {
    let def = prepare(&holed_plate(4, 10., 3., 2.), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let hidden = |e: usize| -> f64 {
        edge_line(&d, 0, e)
            .pieces
            .iter()
            .filter(|p| p.visibility == Visibility::Hidden)
            .map(|p| p.t[1] - p.t[0])
            .sum()
    };
    // Edges 12, 15, 18, ...: each hole's bottom circle (12 box edges first).
    let first = hidden(12);
    assert!(
        first > 0.1 && first < std::f64::consts::TAU - 0.1,
        "part of a bottom circle is hidden by the wall: {first}"
    );
    for k in 1..16 {
        let e = 12 + 3 * k;
        assert!(
            (hidden(e) - first).abs() < 1e-6,
            "hole {k}: {} against {first}",
            hidden(e)
        );
        let top = edge_line(&d, 0, e + 1);
        assert!(
            top.pieces
                .iter()
                .all(|p| p.visibility == Visibility::Visible),
            "hole {k}'s top circle is in front: {:?}",
            top.pieces
        );
    }
}

#[test]
fn coaxial_cylinders_seen_along_their_axis_draw_one_circle() {
    // Eight cylinders stacked along Z, seen from above: all sixteen circles fall on one; only
    // the top one shows, the others are hidden or lie under it.
    let def = prepare(&cylinder(4., 10.), &Options::default()).unwrap();
    let scene: Vec<Placement> = (0..8)
        .map(|k| identity(0, [0., 0., 15. * k as f64]))
        .collect();
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(&[def], &scene, &view, &Options::default(), &never).unwrap();
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
    // The circles meet at every sample point they share; none of that is a crossing (only the
    // seam's ends, where each curve stops, may count): 120 pairs once gave over 100 000.
    assert!(d.stats.crossings <= 4 * 120, "{:?}", d.stats);
    for l in &d.lines {
        let top = l.placement == 7
            && l.source
                == Source::Edge {
                    edge: 1,
                    tangent: false,
                };
        let shown: f64 = l
            .pieces
            .iter()
            .filter(|p| p.visibility == Visibility::Visible && !p.covered)
            .map(|p| p.t[1] - p.t[0])
            .sum();
        if top {
            assert!(
                (shown - std::f64::consts::TAU).abs() < 1e-9,
                "the top circle shows whole: {:?}",
                l.pieces
            );
        } else {
            assert_eq!(
                shown, 0.,
                "placement {} {:?}: {:?}",
                l.placement, l.source, l.pieces
            );
        }
    }
}

#[test]
fn a_few_hundred_placements_draw_as_one() {
    // 300 boxes apart on screen: each is drawn exactly as the first one is.
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene: Vec<Placement> = (0..300)
        .map(|k| identity(0, [4. * (k % 20) as f64, 4. * (k / 20) as f64, 0.]))
        .collect();
    let view = View::new(Vec3::new(0.3, 0.2, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(&[def], &scene, &view, &Options::default(), &never).unwrap();
    assert_eq!(d.lines.len(), 300 * 12);
    let first: Vec<&Line> = d.lines.iter().filter(|l| l.placement == 0).collect();
    assert!(
        first
            .iter()
            .any(|l| l.pieces.iter().any(|p| p.visibility == Visibility::Hidden)),
        "a box hides some of its own edges"
    );
    for (k, chunk) in d.lines.chunks(12).enumerate() {
        for (l, f) in chunk.iter().zip(&first) {
            assert_eq!((l.placement, l.source), (k, f.source));
            assert_eq!(
                l.pieces.len(),
                f.pieces.len(),
                "placement {k} {:?}",
                l.source
            );
            for (p, q) in l.pieces.iter().zip(&f.pieces) {
                assert_eq!(
                    (p.visibility, p.covered),
                    (q.visibility, q.covered),
                    "placement {k} {:?}",
                    l.source
                );
                assert!(
                    (p.t[0] - q.t[0]).abs() < 1e-9 && (p.t[1] - q.t[1]).abs() < 1e-9,
                    "placement {k} {:?}",
                    l.source
                );
            }
        }
    }
}

#[test]
fn chords_only_near_each_other_still_meet_their_crossings() {
    // An arc of radius 1000 sampled as one chord (sag about 5 mm) and a line 1 mm off that chord
    // toward the arc's bulge: all four ends lie within the sag of the other chord, yet the arc
    // crosses the line twice. The crossings must be found, not skipped as a coincidence.
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene = [identity(0, [0.; 3])];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [def];
    let ctx = context(&defs, &scene, &view, &Options::default(), &never).unwrap();
    let arc = C3::Arc {
        o: Vec3::ZERO,
        x: Vec3::new(1., 0., 0.),
        y: Vec3::new(0., 1., 0.),
        r: [1000., 1000.],
        range: [0., 0.2],
    };
    let (a, b) = (arc.at(0.), arc.at(0.2));
    let sag = 1000. * (1. - det::cos(0.1f64));
    let out = Vec3::new(det::cos(0.1f64), det::sin(0.1f64), 0.);
    let line = C3::Line {
        a: a + out,
        b: b + out,
    };
    #[allow(clippy::items_after_statements)] // the track helper beside its one use
    fn track<'a>(view: &View, curve: &'a C3, range: [f64; 2], sag: f64) -> Track<'a> {
        let screen = |t: f64| view.screen(curve.at(t));
        Track {
            placement: 0,
            curve,
            range,
            source: Source::Edge {
                edge: 0,
                tangent: false,
            },
            acc: CurveAccuracy::Analytic,
            own: Vec::new(),
            bound: 0.,
            own_eps: 1e-6,
            own_tol: 0.,
            behind: Vec::new(),
            samples: vec![(range[0], screen(range[0])), (range[1], screen(range[1]))],
            sags: vec![sag],
            splits: Vec::new(),
        }
    }
    let mut tracks = vec![
        track(&view, &arc, [0., 0.2], sag),
        track(&view, &line, [0., 1.], 0.),
    ];
    assert!(sag > 4.9 && ((a + out).dist(a) - 1.).abs() < 1e-12);
    assert_eq!(crossings(&mut tracks, &ctx, &[]).unwrap().0, 2);
    assert!(
        tracks.iter().all(|t| t.splits.len() == 2),
        "{:?}",
        tracks.iter().map(|t| &t.splits).collect::<Vec<_>>()
    );
}

/// Whether two drawings of one view agree: the same lines with the same states, in the same places.
fn assert_same_drawing(a: &Drawing, b: &Drawing, tol: f64) {
    let states = |d: &Drawing| -> Vec<(Visibility, bool, usize)> {
        pieces(d)
            .map(|p| (p.visibility, p.covered, p.geometry.len()))
            .collect()
    };
    assert_eq!(states(a), states(b));
    for (p, q) in pieces(a).zip(pieces(b)) {
        for (g, h) in p.geometry.iter().zip(&q.geometry) {
            for s in [0., 0.5, 1.] {
                assert!(g.point_at(s).dist(h.point_at(s)) < tol, "{g:?} vs {h:?}");
            }
        }
    }
}

#[test]
fn a_rigidly_placed_revolution_draws_as_the_cylinder_it_is() {
    // The side of `cylinder` stored as a revolution of its seam, u along it or u the angle, in
    // place and with the profile and axis 5 mm off, the placement bringing them back.
    let o = Options::default();
    let view = View::new(Vec3::new(1., 0.3, -0.3), Vec3::new(0., 0., 1.)).unwrap();
    let draw = |b: &Brep| {
        let def = prepare(b, &o).unwrap();
        assert_eq!(
            def.report.surfaces.get("cylinder"),
            Some(&1),
            "{:?}",
            def.report
        );
        hidden_lines(&[def], &[identity(0, [0.; 3])], &view, &o, &never).unwrap()
    };
    let want = draw(&cylinder(4., 10.));
    let moved = [
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
        [5., 0., 0., 1.],
    ];
    for (x, matrix) in [(0., IDENTITY), (-5., moved)] {
        for forward in [true, false] {
            let mut placed = cylinder(4., 10.);
            let profile = Box::new(Curve::Line {
                start: [4. + x, 0., 0.],
                end: [4. + x, 0., 10.],
            });
            placed.shells[0].faces[0].surface = Surface::PlacedRevolution {
                profile,
                origin: [x, 0., 0.],
                axis: [0., 0., 1.],
                matrix,
                forward,
            };
            assert_same_drawing(&want, &draw(&placed), 1e-9);
        }
    }
}

#[test]
fn a_placement_that_is_not_rigid_is_refused() {
    let mut placed = cylinder(4., 10.);
    let profile = Box::new(Curve::Line {
        start: [2., 0., 0.],
        end: [2., 0., 10.],
    });
    let matrix = [
        [2., 0., 0., 0.],
        [0., 2., 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    placed.shells[0].faces[0].surface = Surface::PlacedRevolution {
        profile,
        origin: [0.; 3],
        axis: [0., 0., 1.],
        matrix,
        forward: true,
    };
    assert!(matches!(
        prepare(&placed, &Options::default()),
        Err(HlrError::Unsupported("placed revolution surface"))
    ));
}

#[test]
fn a_revolved_circle_is_a_torus_drawn_at_both_equators() {
    // The halves of `torus` stored as revolutions of half circles.
    let half = |a: [f64; 2]| Curve::CircleArc {
        frame: k::Frame {
            origin: [20., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 0., 1.],
        },
        radius: 5.,
        angle: a,
    };
    let mut body = torus(20., 5.);
    let (pi, tau) = (std::f64::consts::PI, std::f64::consts::TAU);
    for (f, a) in body.shells[0].faces.iter_mut().zip([[0., pi], [pi, tau]]) {
        f.surface = Surface::Revolution {
            profile: Box::new(half(a)),
            origin: [0.; 3],
            axis: [0., 0., 1.],
            angle: [0., tau],
        };
    }
    let def = prepare(&body, &Options::default()).unwrap();
    assert_eq!(
        def.report.surfaces.get("torus"),
        Some(&2),
        "{:?}",
        def.report
    );
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert_eq!(d.stats.silhouettes, 2, "{:?}", d.stats);
    assert_eq!(d.stats.uncertain_uncovered, 0, "{:?}", d.stats);
}

/// A record's edge on `curve` over `interval`, its form `nurbs`.
fn bounded_edge(curve: k::Curve, nurbs: Option<k::Curve>, interval: [f64; 2]) -> k::Edge {
    k::Edge {
        curve,
        nurbs,
        interval,
        tolerance: 0.,
    }
}

#[test]
fn an_edge_is_cut_to_its_interval_on_its_unbounded_curve() {
    let close = |a: Vec3, b: [f64; 3]| a.dist(Vec3::new(b[0], b[1], b[2])) < 1e-12;
    // A line through two points, from t = 2 to 3, without and with a form.
    let line = k::Curve::Line {
        start: [0.; 3],
        end: [1., 0., 0.],
    };
    let (c, acc) = C3::of_edge(&bounded_edge(line.clone(), None, [2., 3.])).unwrap();
    assert_eq!(acc, CurveAccuracy::Analytic);
    assert!(
        close(c.at(0.), [2., 0., 0.]) && close(c.at(1.), [3., 0., 0.]),
        "{c:?}"
    );
    let (form, interval) = form::curve(&line, [2., 3.]).unwrap();
    let (c, _) = C3::of_edge(&bounded_edge(line, Some(form), interval)).unwrap();
    assert_eq!(c.domain(), [0., 1.]);
    assert!(
        close(c.at(0.), [2., 0., 0.]) && close(c.at(1.), [3., 0., 0.]),
        "{c:?}"
    );
    // An ellipse's angles come back from its form's parameter.
    let frame = frame_at([1., 2., 3.]);
    let ellipse = k::Curve::Ellipse {
        frame,
        radii: [4., 2.],
    };
    let (form, interval) = form::curve(&ellipse, [0.5, 2.5]).unwrap();
    let (c, _) = C3::of_edge(&bounded_edge(ellipse, Some(form), interval)).unwrap();
    let [a0, a1] = c.domain();
    assert!(
        (a0 - 0.5).abs() < 1e-12 && (a1 - 2.5).abs() < 1e-12,
        "{c:?}"
    );
    assert!(
        close(
            c.at(a0),
            [1. + 4. * det::cos(0.5f64), 2. + 2. * det::sin(0.5f64), 3.]
        ),
        "{c:?}"
    );
    // A polyline between its second and fourth points' middles.
    let points = vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [1., 1., 1.]];
    let (c, _) = C3::of_edge(&bounded_edge(
        k::Curve::Polyline { points },
        None,
        [0.5, 2.5],
    ))
    .unwrap();
    assert_eq!(c.domain(), [0., 3.]);
    assert!(
        close(c.at(0.), [0.5, 0., 0.])
            && close(c.at(1.), [1., 0., 0.])
            && close(c.at(2.), [1., 1., 0.])
            && close(c.at(3.), [1., 1., 0.5]),
        "{c:?}"
    );
    // A cubic spline of two spans, cut across its inner knot: the same points, on its own domain
    // and breaks, its hull and Bezier pieces of the part alone.
    let (knots, points) = (
        vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.],
        vec![
            [0., 0., 0.],
            [1., 3., 0.],
            [2., -3., 1.],
            [3., 3., 0.],
            [4., 0., 2.],
        ],
    );
    let spline = k::Curve::Spline { knots, points };
    let (whole, _) = C3::of_edge(&bounded_edge(spline.clone(), None, [0., 1.])).unwrap();
    let (part, _) = C3::of_edge(&bounded_edge(spline.clone(), None, [0.25, 0.75])).unwrap();
    assert_eq!(part.domain(), [0.25, 0.75]);
    assert_eq!(part.breaks(), vec![0.25, 0.5, 0.75]);
    for k in 0..=20 {
        let t = 0.25 + 0.5 * k as f64 / 20.;
        assert!(part.at(t).dist(whole.at(t)) < 1e-12, "at {t}");
    }
    let hull = part.hull([0.25, 0.75]).unwrap();
    let (first, last) = (hull.first().unwrap(), hull.last().unwrap());
    assert!(
        first.dist(whole.at(0.25)) < 1e-12 && last.dist(whole.at(0.75)) < 1e-12,
        "{hull:?}"
    );
    // Inside one span.
    let (part, _) = C3::of_edge(&bounded_edge(spline.clone(), None, [0.1, 0.2])).unwrap();
    assert_eq!(part.breaks(), vec![0.1, 0.2]);
    assert!(part.at(0.15).dist(whole.at(0.15)) < 1e-12);
    // A traced intersection with a spline leader on its surfaces is that spline, good to its
    // tolerance; with a polyline leader there is no curve to follow.
    let plane = Box::new(k::Surface::Plane {
        origin: [0.; 3],
        u_axis: [1., 0., 0.],
        v_axis: [0., 1., 0.],
    });
    let traced = |leader: k::Curve| k::Curve::SurfaceIntersection {
        surfaces: [plane.clone(), plane.clone()],
        leader: Box::new(leader),
        tolerance: 1e-4,
    };
    let flat = k::Curve::Spline {
        knots: vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.],
        points: vec![
            [0., 0., 0.],
            [1., 3., 0.],
            [2., -3., 0.],
            [3., 3., 0.],
            [4., 0., 0.],
        ],
    };
    let (whole, _) = C3::of_edge(&bounded_edge(flat.clone(), None, [0., 1.])).unwrap();
    let (c, acc) = C3::of_edge(&bounded_edge(traced(flat), None, [0.25, 0.75])).unwrap();
    assert_eq!(
        acc,
        CurveAccuracy::Bounded {
            max_deviation_mm: 1e-4
        }
    );
    assert!(c.at(0.5).dist(whole.at(0.5)) < 1e-12);
    // That spline leaves the plane: it is not their intersection.
    assert!(matches!(
        C3::of_edge(&bounded_edge(traced(spline), None, [0.25, 0.75])),
        Err(HlrError::Unsupported("surface intersection curve"))
    ));
    let leader = k::Curve::Polyline {
        points: vec![[0.; 3], [1., 0., 0.]],
    };
    assert!(matches!(
        C3::of_edge(&bounded_edge(traced(leader), None, [0., 1.])),
        Err(HlrError::Unsupported("surface intersection curve"))
    ));
}

#[test]
fn a_faces_chart_is_where_its_form_lies_on_its_label() {
    // A torus face from a tube start of 0.3: the chart's second coordinate is the tube angle, a
    // third of the way up the tube from there, whichever way round the frame's angle counts.
    let frame = frame_at([1., 0., 0.]);
    let label = k::Surface::Torus {
        frame,
        major_radius: 20.,
        minor_radius: 5.,
        tube_start: 0.3,
    };
    let (form, domain) = form::surface(&label, [[-0.5, 1.], [0.2, 2.]]).unwrap();
    let face = k::Face {
        surface: label,
        nurbs: Some(form.clone()),
        domain,
        loops: Vec::new(),
        bound: 0.,
    };
    let s = S3::of_face(&face).unwrap();
    let [angle, tube] = s.domain();
    assert!(
        (angle[0] + 0.5).abs() < 1e-12 && (angle[1] - 1.).abs() < 1e-12,
        "{angle:?}"
    );
    assert!(
        (tube[0] - 0.5).abs() < 1e-12 && (tube[1] - 2.3).abs() < 1e-12,
        "{tube:?}"
    );
    let eval = SurfaceEval::new(&form).unwrap();
    let p = eval
        .point([
            0.5 * (domain[0][0] + domain[0][1]),
            0.5 * (domain[1][0] + domain[1][1]),
        ])
        .unwrap();
    let uv = s.inverse(p, None).unwrap();
    assert!(s.point(uv).dist(p) < 1e-9, "{uv:?}");
    // A whole turn comes to the periodic chart.
    let label = k::Surface::Cylinder {
        frame: frame_at([0.; 3]),
        radius: 2.,
    };
    let (form, domain) =
        form::surface(&label, [[1., 1. + std::f64::consts::TAU], [-1., 3.]]).unwrap();
    let s = S3::of_face(&k::Face {
        surface: label,
        nurbs: Some(form),
        domain,
        loops: Vec::new(),
        bound: 0.,
    })
    .unwrap();
    assert_eq!(s.periods()[0], Some(std::f64::consts::TAU));
    assert!(s.point([0., 0.]).dist(Vec3::new(2., 0., -1.)) < 1e-12);
    assert!(s.point([0., 1.]).dist(Vec3::new(2., 0., 3.)) < 1e-12);
}

#[test]
fn a_form_turned_against_its_label_keeps_the_face_on_the_loops_side() {
    // The north hemisphere, its form with u and v swapped so its natural normal points in: its
    // loop, stored about that normal, runs the other way round the equator, and in a chart with
    // both hemispheres (a recognised patch's would be) the face must still be the north one. The
    // same loop on the unturned form is the south hemisphere's.
    let tau = std::f64::consts::TAU;
    let half = std::f64::consts::FRAC_PI_2;
    let label = k::Surface::Sphere {
        frame: frame_at([0.; 3]),
        radius: 10.,
    };
    let chart = S3::bounded(&label, [[0., tau], [-half, half]]).unwrap();
    let circle = k::Curve::Circle {
        frame: frame_at([0.; 3]),
        radius: 10.,
    };
    let (edge_form, interval) = form::curve(&circle, [0., tau]).unwrap();
    let edge = bounded_edge(circle, Some(edge_form), interval);
    let curves = vec![C3::of_edge(&edge).unwrap().0];
    let backward = k::Loop::Edges {
        edges: vec![k::OrientedEdge {
            edge: 0,
            forward: false,
        }],
    };
    let (form, domain) = form::surface(&label, [[0., tau], [0., half]]).unwrap();
    let k::Surface::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = form.clone()
    else {
        panic!("a sphere's form is rational")
    };
    let columns = homogeneous[0].len();
    let swapped = (0..columns)
        .map(|j| homogeneous.iter().map(|row| row[j]).collect())
        .collect();
    let turned = k::Face {
        surface: label.clone(),
        nurbs: Some(k::Surface::RationalSpline {
            u_knots: v_knots,
            v_knots: u_knots,
            homogeneous: swapped,
        }),
        domain: [domain[1], domain[0]],
        loops: vec![backward.clone()],
        bound: 0.,
    };
    assert_eq!(
        form_turns(&turned.surface, turned.nurbs.as_ref(), turned.domain),
        Some(true)
    );
    let north = trim::build(&turned, &curves, &chart, 64);
    assert_eq!(
        (north.contains([1., 1.]), north.contains([1., -1.])),
        (Some(true), Some(false))
    );
    let (form, domain) = form::surface(&label, [[0., tau], [-half, 0.]]).unwrap();
    let plain = k::Face {
        surface: label,
        nurbs: Some(form),
        domain,
        loops: vec![backward],
        bound: 0.,
    };
    assert_eq!(
        form_turns(&plain.surface, plain.nurbs.as_ref(), plain.domain),
        Some(false)
    );
    let south = trim::build(&plain, &curves, &chart, 64);
    assert_eq!(
        (south.contains([1., 1.]), south.contains([1., -1.])),
        (Some(false), Some(true))
    );
}

#[test]
fn a_sphere_with_an_inner_hole_loop_keeps_its_interior_and_outlines() {
    // Issue #20602: a hole cut into a closed sphere face has no outer boundary loop,
    // so its chart area is negative (inner hole loop runs clockwise). Walking the loop,
    // the face's material is on the left, so sigma must follow loops_left (+1.0) rather
    // than area.signum() (-1.0).
    let tau = std::f64::consts::TAU;
    let half = std::f64::consts::FRAC_PI_2;
    let label = k::Surface::Sphere {
        frame: frame_at([0.; 3]),
        radius: 10.,
    };
    let chart = S3::bounded(&label, [[0., tau], [-half, half]]).unwrap();
    // A circle at x = 9.0 on the sphere of radius 10: y^2 + z^2 = 100 - 81 = 19.
    let r_hole = 19.0_f64.sqrt();
    let circle = k::Curve::Circle {
        frame: k::Frame {
            origin: [9., 0., 0.],
            x_axis: [0., 1., 0.],
            y_axis: [0., 0., 1.],
        },
        radius: r_hole,
    };
    let (edge_form, interval) = form::curve(&circle, [0., tau]).unwrap();
    let edge = bounded_edge(circle, Some(edge_form), interval);
    let curves = vec![C3::of_edge(&edge).unwrap().0];
    let hole_loop = k::Loop::Edges {
        edges: vec![k::OrientedEdge {
            edge: 0,
            forward: false,
        }],
    };
    let (form, domain) = form::surface(&label, [[0., tau], [-half, half]]).unwrap();
    let holed_sphere = k::Face {
        surface: label,
        nurbs: Some(form),
        domain,
        loops: vec![hole_loop],
        bound: 0.,
    };
    let trimmed = trim::build(&holed_sphere, &curves, &chart, 64);
    assert!(trimmed.unsupported.is_none());
    // (u, v) near [0., 0.] is inside the hole -> contains should be false.
    // (u, v) away from [0., 0.] (e.g. at the back [pi, 0.] or [1.5, 0.5]) is face material -> contains should be true.
    assert_eq!(trimmed.contains([0., 0.]), Some(false));
    assert_eq!(trimmed.contains([std::f64::consts::PI, 0.]), Some(true));
    assert_eq!(trimmed.contains([1.5, 0.5]), Some(true));
}

#[test]
fn an_edge_no_face_uses_is_drawn_like_any_other() {
    // A wire beside a box, in the box's shell.
    let mut b = cuboid([0.; 3], [1.; 3]);
    let v = b.shells[0].vertices.len() as u32;
    b.shells[0].vertices.extend([[3., 0., 0.], [3., 0., 1.]]);
    b.shells[0].edges.push(Edge {
        vertices: [v, v + 1],
        curve: Curve::Line {
            start: [3., 0., 0.],
            end: [3., 0., 1.],
        },
    });
    let def = prepare(&b, &Options::default()).unwrap();
    assert_eq!(def.report.edges, 13);
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(
        edge_line(&d, 0, 12)
            .pieces
            .iter()
            .all(|p| p.visibility == Visibility::Visible),
        "{d:?}"
    );
}

/// A traced intersection is drawn from its spline leader only where that spline lies on both
/// surfaces, so the drawn line is the true intersection to the record's tolerance. The top rim of
/// a cylinder of radius 10 and height 10, stored as the meeting of its side and the plane z = 10,
/// its leader four cubic quarter circles (2.8e-3 from the circle at most): seen from above the
/// drawn rim is that circle, and from the side the plane, within the tolerance. The same leader
/// 1 mm off the plane is refused: it would draw a wrong line.
#[test]
fn a_traced_rim_is_drawn_on_the_true_intersection_or_refused() {
    let tolerance = 5e-3;
    let k = 10. * 4. / 3. * det::tan(std::f64::consts::FRAC_PI_8);
    let knots = vec![
        0., 0., 0., 0., 1., 1., 1., 2., 2., 2., 3., 3., 3., 4., 4., 4., 4.,
    ];
    let quarter = [
        [10., 0.],
        [10., k],
        [k, 10.],
        [0., 10.],
        [-k, 10.],
        [-10., k],
        [-10., 0.],
        [-10., -k],
        [-k, -10.],
        [0., -10.],
        [k, -10.],
        [10., -k],
        [10., 0.],
    ];
    let traced = |z: f64| {
        let mut body = cylinder(10., 10.);
        let side = Box::new(body.shells[0].faces[0].surface.clone());
        let top = Box::new(Surface::Plane {
            origin: [0., 0., 10.],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        });
        let points = quarter.iter().map(|[x, y]| [*x, *y, z]).collect();
        let leader = Box::new(Curve::Spline {
            knots: knots.clone(),
            points,
        });
        body.shells[0].edges[1].curve = Curve::SurfaceIntersection {
            surfaces: [side, top],
            leader,
            tolerance,
        };
        body
    };
    let o = Options::default();
    let def = prepare(&traced(10.), &o).unwrap();
    let rim_points = |view: &View| -> Vec<[f64; 2]> {
        let d = hidden_lines(
            std::slice::from_ref(&def),
            &[identity(0, [0.; 3])],
            view,
            &o,
            &never,
        )
        .unwrap();
        let rim: Vec<_> = d
            .lines
            .iter()
            .filter(|l| matches!(l.source, Source::Edge { edge: 1, .. }))
            .flat_map(|l| &l.pieces)
            .flat_map(|p| p.points.iter().copied())
            .collect();
        assert!(rim.len() > 16, "{rim:?}");
        rim
    };
    let above = rim_points(&View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap());
    assert!(
        above
            .iter()
            .all(|p| (det::hypot(p[0], p[1]) - 10.).abs() <= tolerance),
        "{above:?}"
    );
    let spread = |at: usize| {
        above.iter().map(|p| p[at]).fold(f64::MIN, f64::max)
            - above.iter().map(|p| p[at]).fold(f64::MAX, f64::min)
    };
    assert!(spread(0) > 19.9 && spread(1) > 19.9, "the whole circle");
    let side = rim_points(&View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap());
    let height = side.first().map_or(f64::NAN, |p| p[1]);
    let lowest = hidden_lines(
        std::slice::from_ref(&def),
        &[identity(0, [0.; 3])],
        &View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap(),
        &o,
        &never,
    )
    .unwrap();
    let bottom = lowest
        .lines
        .iter()
        .filter(|l| matches!(l.source, Source::Edge { edge: 0, .. }))
        .flat_map(|l| &l.pieces)
        .flat_map(|p| p.points.iter())
        .next()
        .map_or(f64::NAN, |p| p[1]);
    assert!(
        side.iter().all(|p| (p[1] - height).abs() <= tolerance)
            && ((height - bottom) - 10.).abs() <= tolerance,
        "{side:?} over {bottom}"
    );
    let off = prepare(&traced(11.), &o).err();
    assert!(
        matches!(
            off,
            Some(HlrError::Unsupported("surface intersection curve"))
        ),
        "{off:?}"
    );
}

/// Turned `a` radians about Z, standing at `t`.
fn turned_about_z(body: usize, a: f64, t: [f64; 3]) -> Placement {
    let (c, s) = (det::cos(a), det::sin(a));
    Placement {
        body,
        rotation: [
            Vec3::new(c, s, 0.),
            Vec3::new(-s, c, 0.),
            Vec3::new(0., 0., 1.),
        ],
        translation: Vec3::new(t[0], t[1], t[2]),
    }
}

/// A mixed scene: boxes (two touching), cylinders, a sphere, a torus seen obliquely (body 3,
/// a traced and sampled silhouette) and a left-out freeform patch over them, some placements
/// sharing a body and a turn.
fn mixed_scene(o: &Options) -> (Vec<Prepared>, Vec<Placement>) {
    let defs = vec![
        prepare(&cuboid([0.; 3], [8.; 3]), o).unwrap(),
        prepare(&cylinder(4., 10.), o).unwrap(),
        prepare(&sphere(4.), o).unwrap(),
        prepare(&torus(5., 1.5), o).unwrap(),
        prepare(&twisted_patch(), o).unwrap(),
    ];
    let mut scene = vec![
        identity(0, [0.; 3]),
        identity(0, [8., 0., 0.]),
        identity(3, [4., 4., 12.]),
        identity(4, [6., 2., 20.]),
    ];
    for k in 0..12 {
        let body = [1, 2, 0][k % 3];
        // Every other placement repeats an earlier turn: those share their silhouettes.
        scene.push(turned_about_z(
            body,
            0.4 * (k / 2) as f64,
            [
                3. + 5. * (k % 4) as f64,
                -6. - 5. * (k / 4) as f64,
                (k % 3) as f64,
            ],
        ));
    }
    (defs, scene)
}

/// Timing (`cargo test --release -p solidcore --lib hlr_timing -- --ignored --nocapture`).
/// Each scene is drawn on one thread, two workers and one worker per core, in a rotated order
/// over three rounds; the first round's drawings must not depend on the thread count (compared
/// outside the timed part). Scenes: 100 placements (`SOLIDCRAFT_BENCH_HLR=N` for N) of four
/// bodies each turned differently; the same grid at one turn sharing four definitions, against
/// one definition prepared per placement; and sixteen thin bars seen from above, crossing 8x8.
/// The first of the four phases is grouping, silhouette tracing, tracks and screen sampling.
#[test]
#[ignore = "a timing run, not a check"]
fn hlr_timing() {
    let n = std::env::var("SOLIDCRAFT_BENCH_HLR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(100);
    let o = Options::default();
    let bodies = [
        cuboid([0.; 3], [8.; 3]),
        cylinder(4., 10.),
        sphere(4.),
        torus(5., 1.5),
    ];
    let started = std::time::Instant::now();
    let shared: Vec<Prepared> = bodies.iter().map(|b| prepare(b, &o).unwrap()).collect();
    eprintln!(
        "prepare {} bodies: {:.3} s",
        shared.len(),
        started.elapsed().as_secs_f64()
    );
    let started = std::time::Instant::now();
    let own: Vec<Prepared> = (0..n)
        .map(|k| prepare(&bodies[k % 4], &o).unwrap())
        .collect();
    eprintln!(
        "prepare {n} definitions: {:.3} s",
        started.elapsed().as_secs_f64()
    );
    let at = |k: usize| [14. * (k % 10) as f64, 14. * (k / 10) as f64, 0.];
    let turned: Vec<Placement> = (0..n)
        .map(|k| turned_about_z(k % 4, 0.07 * k as f64, at(k)))
        .collect();
    let alike: Vec<Placement> = (0..n).map(|k| turned_about_z(k % 4, 0.3, at(k))).collect();
    let unshared: Vec<Placement> = (0..n).map(|k| turned_about_z(k, 0.3, at(k))).collect();
    let bar = vec![prepare(&cuboid([-18., -0.5, 0.], [18., 0.5, 1.]), &o).unwrap()];
    let half = std::f64::consts::FRAC_PI_2;
    let bars: Vec<Placement> = (0..8)
        .map(|k| identity(0, [0., -14. + 4. * k as f64, 0.]))
        .chain((0..8).map(|k| turned_about_z(0, half, [-14. + 4. * k as f64, 0., 2.])))
        .collect();
    let iso = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let top = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let scenes: [(&str, &[Prepared], &[Placement], &View); 4] = [
        ("turned", &shared, &turned, &iso),
        ("alike, shared", &shared, &alike, &iso),
        ("alike, unshared", &own, &unshared, &iso),
        ("bars", &bar, &bars, &top),
    ];
    for (name, defs, scene, view) in scenes {
        let mut drawn = Vec::new();
        for round in 0..3 {
            for i in 0..3 {
                let threads = [1, 2, 0][(round + i) % 3];
                let started = std::time::Instant::now();
                let d = hidden_lines(defs, scene, view, &Options { threads, ..o }, &never).unwrap();
                let seconds = started.elapsed().as_secs_f64();
                let s = &d.stats;
                eprintln!("{name}, {} placements, threads {threads}: {seconds:.3} s, phases {:.0?} ms, {} rays", scene.len(), s.phase_ms, s.rays);
                if round == 0 {
                    drawn.push(fingerprint(d));
                }
            }
        }
        assert!(
            drawn.windows(2).all(|w| w[0] == w[1]),
            "{name}: the thread count changed the drawing"
        );
    }
}

#[test]
fn permuting_or_removing_placements_moves_only_their_lines() {
    // One prepared box at three positions far apart on screen, so none hides another: every
    // line names its placement by its current index, whatever the order or count.
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let at = [[0., 0., 0.], [6., -6., 0.], [-6., 6., 0.]];
    let draw = |order: &[usize]| {
        let scene: Vec<Placement> = order.iter().map(|&i| identity(0, at[i])).collect();
        hidden_lines(
            std::slice::from_ref(&def),
            &scene,
            &view,
            &Options::default(),
            &never,
        )
        .unwrap()
    };
    // Each line keyed by the position it was placed at: bit for bit, or with its pieces' ends
    // rounded to 1e-9 mm (the view-local frame follows the scene, so a smaller scene rounds
    // its coordinates differently in the last bits).
    let lines = |order: &[usize], exact: bool| {
        let r = |v: f64| (v * 1e9).round() / 1e9 + 0.;
        let mut keyed: Vec<(usize, String)> = draw(order)
            .lines
            .iter()
            .map(|l| {
                let pieces = if exact {
                    format!("{:?}", l.pieces)
                } else {
                    let rounded: Vec<_> = l
                        .pieces
                        .iter()
                        .map(|p| {
                            let ends: Vec<_> = p
                                .geometry
                                .iter()
                                .map(|g| match g {
                                    Seg2::Line { a, b } => [r(a.x), r(a.y), r(b.x), r(b.y)],
                                    _ => [f64::NAN; 4],
                                })
                                .collect();
                            format!(
                                "{:?} {:?} {} {:?} {ends:?}",
                                p.t.map(r),
                                p.visibility,
                                p.covered,
                                p.accuracy
                            )
                        })
                        .collect();
                    format!("{rounded:?}")
                };
                (order[l.placement], format!("{:?} {pieces}", l.source))
            })
            .collect();
        keyed.sort();
        keyed
    };
    let base = lines(&[0, 1, 2], true);
    assert_eq!(base.iter().filter(|(p, _)| *p == 1).count(), 12, "{base:?}");
    for order in [[2, 0, 1], [1, 2, 0]] {
        assert_eq!(lines(&order, true), base, "{order:?}");
    }
    let without: Vec<_> = lines(&[0, 1, 2], false)
        .into_iter()
        .filter(|(p, _)| *p != 1)
        .collect();
    assert_eq!(lines(&[0, 2], false), without);
    // Analytic and exact: each box draws the first one's lines moved by its own screen offset.
    let d = draw(&[0, 1, 2]);
    for (p, offset) in at.iter().enumerate().skip(1) {
        let [dx, dy] = view.screen(Vec3::new(offset[0], offset[1], offset[2]));
        for l in d.lines.iter().filter(|l| l.placement == p) {
            let first = d
                .lines
                .iter()
                .find(|f| f.placement == 0 && f.source == l.source)
                .unwrap();
            assert_eq!(l.pieces.len(), first.pieces.len(), "{:?}", l.source);
            for (a, b) in l.pieces.iter().zip(&first.pieces) {
                assert_eq!((a.visibility, a.accuracy), (b.visibility, b.accuracy));
                assert!(
                    matches!(a.accuracy, CurveAccuracy::Analytic),
                    "{:?}",
                    a.accuracy
                );
                for (g, h) in a.geometry.iter().zip(&b.geometry) {
                    let (Seg2::Line { a: ga, b: gb }, Seg2::Line { a: ha, b: hb }) = (g, h) else {
                        panic!("a box edge is a line: {g:?}")
                    };
                    for (u, v) in [(ga, ha), (gb, hb)] {
                        assert!(
                            (u.x - v.x - dx).abs() < 1e-9 && (u.y - v.y - dy).abs() < 1e-9,
                            "{u:?} vs {v:?} + ({dx}, {dy})"
                        );
                    }
                }
            }
        }
    }
}

/// Everything a drawing holds, phase timings left out.
fn fingerprint(mut d: Drawing) -> String {
    d.stats.phase_ms = [0.; 4];
    format!("{d:?}")
}

#[test]
fn serial_and_parallel_work_draw_the_same_bits() {
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    // Freeform faces handled and tangent edges left out change every phase's work; once more
    // than one thread is enough to compare there.
    let freeform = Options {
        freeform: true,
        tangent_edges: false,
        ..Options::default()
    };
    for (base, counts) in [
        (Options::default(), &[2, 3, 8, 0][..]),
        (freeform, &[4][..]),
    ] {
        let (defs, scene) = mixed_scene(&base);
        let run = |threads: usize| {
            hidden_lines(&defs, &scene, &view, &Options { threads, ..base }, &never).unwrap()
        };
        let serial = run(1);
        assert!(
            serial.stats.crossings > 0 && serial.stats.pieces > serial.stats.tracks,
            "{:?}",
            serial.stats
        );
        assert!(
            base.freeform || serial.stats.uncertain_pieces > 0,
            "the patch casts its shadow: {:?}",
            serial.stats
        );
        let serial = fingerprint(serial);
        for &threads in counts {
            assert!(
                fingerprint(run(threads)) == serial,
                "{threads} threads differ from one"
            );
        }
    }
}

#[test]
fn silhouettes_serial_and_parallel_draw_the_same_bits() {
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    let placed = turned_about_z(0, 0.3, [0.; 3]);
    let def = prepare(&torus(5., 1.5), &Options::default()).unwrap();
    let run = |threads: usize| {
        let sils = silhouettes_on(
            &def,
            &placed,
            &view,
            &Options {
                threads,
                ..Options::default()
            },
            &Threads,
        )
        .unwrap();
        format!("{sils:?}")
    };
    let serial = run(1);
    assert_ne!(serial, "[]");
    for threads in [2, 4, 8, 0] {
        assert_eq!(run(threads), serial, "{threads} threads differ from one");
    }
}

#[test]
fn placements_sharing_a_body_and_turn_draw_as_unshared_ones() {
    // The second placement shares the first one's silhouettes; with its own copy of the body
    // it traces them again. The drawings are the same.
    let o = Options::default();
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    let scene = [
        turned_about_z(0, 0.3, [0.; 3]),
        turned_about_z(0, 0.3, [9., 3., 1.]),
    ];
    let shared = hidden_lines(
        &[prepare(&torus(5., 1.5), &o).unwrap()],
        &scene,
        &view,
        &o,
        &never,
    )
    .unwrap();
    let defs = [
        prepare(&torus(5., 1.5), &o).unwrap(),
        prepare(&torus(5., 1.5), &o).unwrap(),
    ];
    let own = hidden_lines(
        &defs,
        &[
            scene[0],
            Placement {
                body: 1,
                ..scene[1]
            },
        ],
        &view,
        &o,
        &never,
    )
    .unwrap();
    assert!(shared.stats.silhouettes > 0);
    assert!(fingerprint(shared) == fingerprint(own));
}

#[test]
fn budgets_hold_for_the_whole_call_on_any_number_of_threads() {
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    let (defs, mut scene) = mixed_scene(&Options::default());
    // The torus's tracing is slow and adds nothing here.
    scene.retain(|p| p.body != 3);
    let all = hidden_lines(
        &defs,
        &scene,
        &view,
        &Options {
            threads: 1,
            ..Options::default()
        },
        &never,
    )
    .unwrap();
    let (rays, tracks) = (all.stats.rays, all.stats.tracks);
    for threads in [1, 4] {
        let o = Options {
            threads,
            ..Options::default()
        };
        let run = |o: Options| hidden_lines(&defs, &scene, &view, &o, &never);
        assert_eq!(
            run(Options {
                max_rays: rays,
                ..o
            })
            .map(|d| d.stats.rays)
            .ok(),
            Some(rays),
            "{threads} threads"
        );
        assert!(
            matches!(
                run(Options {
                    max_rays: rays - 1,
                    ..o
                }),
                Err(HlrError::Budget("ray"))
            ),
            "{threads} threads"
        );
        assert!(
            run(Options {
                max_tracks: tracks,
                ..o
            })
            .is_ok(),
            "{threads} threads"
        );
        assert!(
            matches!(
                run(Options {
                    max_tracks: tracks - 1,
                    ..o
                }),
                Err(HlrError::Budget("curve"))
            ),
            "{threads} threads"
        );
    }
}

#[test]
fn workers_poll_cancellation() {
    // Cancelled only when asked from another thread than the caller's: every parallel item
    // runs on a worker, which asks before it starts.
    let caller = std::thread::current().id();
    let elsewhere = move || std::thread::current().id() != caller;
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    let (defs, mut scene) = mixed_scene(&Options::default());
    scene.retain(|p| p.body != 3);
    let run = |threads: usize, cancel: &(dyn Fn() -> bool + Sync)| {
        hidden_lines(
            &defs,
            &scene,
            &view,
            &Options {
                threads,
                ..Options::default()
            },
            cancel,
        )
    };
    assert!(run(1, &elsewhere).is_ok());
    assert!(matches!(run(4, &elsewhere), Err(HlrError::Cancelled)));
    // Cancelled part way through, wherever it is noticed, the call ends cancelled.
    for after in [1, 10, 40] {
        let polls = AtomicUsize::new(0);
        let late = || polls.fetch_add(1, Ordering::Relaxed) >= after;
        assert!(
            matches!(run(4, &late), Err(HlrError::Cancelled)),
            "after {after} polls"
        );
    }
}

#[test]
fn a_failing_or_panicking_worker_stops_the_work_without_escaping() {
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let ctx = || {
        context(
            &[],
            &[],
            &view,
            &Options {
                threads: 4,
                ..Options::default()
            },
            &never,
        )
        .unwrap()
    };
    let items: Vec<usize> = (0..200).collect();
    assert_eq!(
        ctx().map(&items, 1, |i| Ok(i * 3)).unwrap(),
        items.iter().map(|i| i * 3).collect::<Vec<_>>()
    );
    assert!(matches!(
        ctx().map(&items, 1, |i| if *i == 50 {
            Err(HlrError::Budget("test"))
        } else {
            Ok(*i)
        }),
        Err(HlrError::Budget("test"))
    ));
    let out = ctx().map(&items, 1, |i| {
        assert_ne!(*i, 37, "a panicking item is the call's error");
        Ok(*i)
    });
    assert!(matches!(out, Err(HlrError::Internal(_))), "{out:?}");
}

#[test]
fn a_panicking_worker_stops_the_other_workers() {
    // The worker that takes item 1 waits until the one that panicked on item 0 has exited
    // (its thread-local is dropped last), so by then the panic is known: no further item runs.
    struct OnExit(Option<std::sync::mpsc::Sender<()>>);
    impl Drop for OnExit {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.send(());
            }
        }
    }
    thread_local!(static EXIT: std::cell::RefCell<OnExit> = const { std::cell::RefCell::new(OnExit(None)) });
    let (tx, rx) = std::sync::mpsc::channel();
    let rx = std::sync::Mutex::new(rx);
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let ctx = context(
        &[],
        &[],
        &view,
        &Options {
            threads: 2,
            ..Options::default()
        },
        &never,
    )
    .unwrap();
    let ran = AtomicUsize::new(0);
    let items: Vec<usize> = (0..200).collect();
    let out = ctx.map(&items, 1, |i| {
        ran.fetch_add(1, Ordering::Relaxed);
        if *i == 0 {
            EXIT.with(|exit| exit.borrow_mut().0 = Some(tx.clone()));
            panic!("item 0 panics");
        }
        if *i == 1 {
            let _ = rx.lock().map(|rx| rx.recv());
        }
        Ok(*i)
    });
    assert!(matches!(out, Err(HlrError::Internal(_))), "{out:?}");
    // Item 1 runs only if the other worker took it before the panic; without the stop, all 200 would.
    let ran = ran.load(Ordering::Relaxed);
    assert!(ran <= 2, "{ran} items ran");
}

#[test]
fn scenes_and_trims_beyond_the_shared_limits_are_refused() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let crowd = vec![identity(0, [0.; 3]); MAX_ITEMS + 1];
    assert!(matches!(
        hidden_lines(&[def], &crowd, &view, &Options::default(), &never),
        Err(HlrError::Budget("placement"))
    ));
    for trim_samples in [0, MAX_TRIM_SAMPLES + 1] {
        assert!(matches!(
            prepare(
                &cuboid([0.; 3], [1.; 3]),
                &Options {
                    trim_samples,
                    ..Options::default()
                }
            ),
            Err(HlrError::Invalid(_))
        ));
    }
    // (That these are SolidCraft's section limit too is SolidCraft's to check: the kernel has
    // no section.)
    assert_eq!(Options::default().max_tracks, MAX_ITEMS);
}

/// A disc bounded by one closed cubic spline through `n` control points on a wavy circle of
/// radius `r`: `n - 3` knot spans, never taken for a circle.
fn wavy_disc(r: f64, n: usize) -> Brep {
    let tau = std::f64::consts::TAU;
    let points: Vec<[f64; 3]> = (0..n)
        .map(|i| {
            let a = tau * (i % (n - 1)) as f64 / (n - 1) as f64;
            let rho = r * (1. + 0.01 * det::sin(7. * a));
            [rho * det::cos(a), rho * det::sin(a), 0.]
        })
        .collect();
    let spans = n - 3;
    let knots: Vec<f64> = (0..n + 4)
        .map(|i| (i.saturating_sub(3).min(spans)) as f64 / spans as f64)
        .collect();
    Brep {
        shells: vec![Shell {
            vertices: vec![points[0]],
            edges: vec![Edge {
                vertices: [0, 0],
                curve: Curve::Spline { knots, points },
            }],
            faces: vec![Face {
                loops: vec![vec![uses(0, true)]],
                surface: Surface::Plane {
                    origin: [0.; 3],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            }],
        }],
    }
}

/// The track of a placement's first edge, unsampled.
fn first_edge_track(def: &Prepared) -> Track<'_> {
    let e = &def.edges[0];
    Track {
        placement: 0,
        curve: &e.curve,
        range: e.curve.domain(),
        source: Source::Edge {
            edge: 0,
            tangent: false,
        },
        acc: e.acc,
        own: e.faces.clone(),
        bound: 0.,
        own_eps: 1e-6,
        own_tol: 0.,
        behind: Vec::new(),
        samples: Vec::new(),
        sags: Vec::new(),
        splits: Vec::new(),
    }
}

#[test]
fn long_items_poll_cancellation_inside_them() {
    let o = Options::default();
    let view = View::new(Vec3::new(-1., -0.8, -0.6), Vec3::new(0., 0., 1.)).unwrap();
    // Sampling one long spline is one item: it asks again at every refinement pass.
    let defs = [prepare(&wavy_disc(50., 1000), &o).unwrap()];
    let scene = [identity(0, [0.; 3])];
    let track = first_edge_track(&defs[0]);
    let polls = AtomicUsize::new(0);
    let counting = || {
        polls.fetch_add(1, Ordering::Relaxed);
        false
    };
    let ctx = context(&defs, &scene, &view, &o, &counting).unwrap();
    let (samples, _) = screen_samples(&track, &ctx).unwrap();
    assert!(
        samples.len() > 1000 && polls.load(Ordering::Relaxed) >= 2,
        "{} samples, {polls:?} polls",
        samples.len()
    );
    let ctx = context(&defs, &scene, &view, &o, &|| true).unwrap();
    assert!(matches!(
        screen_samples(&track, &ctx),
        Err(HlrError::Cancelled)
    ));
    // Tracing a body's silhouettes is one item: it asks again before each surface.
    let (a, b) = (torus(5., 1.5), torus(9., 1.));
    let two = prepare(
        &Brep {
            shells: vec![a.shells[0].clone(), b.shells[0].clone()],
        },
        &o,
    )
    .unwrap();
    let ctx = context(&[], &[], &view, &o, &never).unwrap();
    assert_eq!(
        body_silhouettes(&two, view.d, None, &o, &ctx, false)
            .unwrap()
            .len(),
        2
    );
    let polls = AtomicUsize::new(0);
    let second = || polls.fetch_add(1, Ordering::Relaxed) >= 1;
    let ctx = context(&[], &[], &view, &o, &second).unwrap();
    assert!(matches!(
        body_silhouettes(&two, view.d, None, &o, &ctx, false),
        Err(HlrError::Cancelled)
    ));
    // One surface in two faces: it asks again before each face its curves are trimmed to, and
    // a cancellation seen there drops the partial curves even if the callback changes its mind.
    let halves = prepare(&torus(5., 1.5), &o).unwrap();
    let polls = AtomicUsize::new(0);
    let counting = || {
        polls.fetch_add(1, Ordering::Relaxed);
        false
    };
    let ctx = context(&[], &[], &view, &o, &counting).unwrap();
    assert_eq!(
        body_silhouettes(&halves, view.d, None, &o, &ctx, false)
            .unwrap()
            .len(),
        1
    );
    assert!(polls.load(Ordering::Relaxed) >= 3, "{polls:?} polls");
    let polls = AtomicUsize::new(0);
    let once = || polls.fetch_add(1, Ordering::Relaxed) == 1;
    let ctx = context(&[], &[], &view, &o, &once).unwrap();
    assert!(matches!(
        body_silhouettes(&halves, view.d, None, &o, &ctx, false),
        Err(HlrError::Cancelled)
    ));
    // Many faces: forming the sets asks too, before any surface is traced.
    let shells = (0..50)
        .map(|k| {
            cuboid([2. * k as f64, 0., 0.], [2. * k as f64 + 1., 1., 1.])
                .shells
                .remove(0)
        })
        .collect();
    let boxes = prepare(&Brep { shells }, &o).unwrap();
    let ctx = context(&[], &[], &view, &o, &|| true).unwrap();
    assert!(matches!(
        body_silhouettes(&boxes, view.d, None, &o, &ctx, false),
        Err(HlrError::Cancelled)
    ));
    // One chord across the boxes of many left-out faces: it asks every 1024 boxes.
    let defs = [prepare(&cuboid([0.; 3], [1.; 3]), &o).unwrap()];
    let top = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let mut track = first_edge_track(&defs[0]);
    let ctx = context(&defs, &scene, &top, &o, &never).unwrap();
    (track.samples, track.sags) = screen_samples(&track, &ctx).unwrap();
    // The prepared box stands at its centre: edge 0 runs from (-0.5, -0.5) to (0.5, -0.5).
    assert_eq!(track.samples.len(), 2, "one chord");
    let across = (1..2000)
        .map(|k| Shadow {
            lo: [k as f64 / 2000. - 0.5 - 1e-4, -1.],
            hi: [k as f64 / 2000. - 0.5 + 1e-4, 1.],
            near: -10.,
        })
        .collect();
    let shadows = ShadowIndex::new(across).unwrap();
    assert_eq!(
        shadow_cuts(&track, &ctx, &shadows, &AtomicUsize::new(0))
            .unwrap()
            .len(),
        2 * 1999
    );
    let ctx = context(&defs, &scene, &top, &o, &|| true).unwrap();
    assert!(matches!(
        shadow_cuts(&track, &ctx, &shadows, &AtomicUsize::new(0)),
        Err(HlrError::Cancelled)
    ));
}

#[test]
fn spline_points_and_hulls_come_from_their_own_knot_spans() {
    // Uniform knots, and repeated inner knots with an end span of their own.
    let wavy = wavy_disc(50., 300);
    let Curve::Spline { knots, points } = &wavy.shells[0].edges[0].curve else {
        panic!("a spline edge")
    };
    let repeated = Curve::Spline {
        knots: vec![0., 0., 0., 0., 0.2, 0.2, 0.5, 0.5, 0.5, 0.8, 1., 1., 1., 1.],
        points: (0..10)
            .map(|i| [i as f64, ((i * 7) % 5) as f64, (i % 3) as f64])
            .collect(),
    };
    for curve in [
        Curve::Spline {
            knots: knots.clone(),
            points: points.clone(),
        },
        repeated,
    ] {
        let c = C3::bounded(&curve.label(), curve.extent()).unwrap();
        let C3::Spline {
            degree,
            knots,
            pieces,
            ..
        } = &c
        else {
            panic!("a spline")
        };
        let [t0, t1] = c.domain();
        let ts = knots
            .iter()
            .copied()
            .chain((0..=997).map(|i| t0 + (t1 - t0) * i as f64 / 997.))
            .filter(|t| *t >= t0 && *t <= t1);
        for t in ts {
            // The point from the Bézier piece holding t, against de Boor's.
            let (span, ctrl) = pieces.iter().find(|(s, _)| s[0] <= t && t <= s[1]).unwrap();
            let q = bezier_point(ctrl, (t - span[0]) / (span[1] - span[0])).unwrap();
            assert!(
                q.dist(c.at(t)) < 1e-9,
                "t = {t}: {q:?} against {:?}",
                c.at(t)
            );
        }
        // A part's hull holds the control points of exactly the pieces it overlaps.
        for (a, b) in [
            (t0, t1),
            (t0 + 0.3 * (t1 - t0), t0 + 0.31 * (t1 - t0)),
            (t0 + 0.5 * (t1 - t0), t1),
        ] {
            let overlapping = pieces.iter().filter(|(s, _)| s[0] < b && s[1] > a).count();
            assert_eq!(
                c.hull([a, b]).map_or(0, |h| h.len()),
                overlapping * (degree + 1),
                "part {a}..{b}"
            );
        }
    }
}

#[test]
fn a_body_with_a_freeform_face_is_found_before_its_faces_are_trimmed() {
    let (patch, _) = twisted_patch().body();
    let o = Options::default();
    assert!(prepare_unless_freeform(&patch, &o, &never)
        .unwrap()
        .is_none());
    let with = Options {
        freeform: true,
        ..Options::default()
    };
    let whole = prepare_unless_freeform(&patch, &with, &never).unwrap();
    assert_eq!(whole.unwrap().report.freeform_faces, vec![0]);
    let bad = Options {
        trim_samples: 0,
        ..Options::default()
    };
    assert!(matches!(
        prepare_unless_freeform(&patch, &bad, &never),
        Err(HlrError::Invalid("trim samples"))
    ));
}

#[test]
fn a_body_without_freeform_faces_is_prepared_and_drawn_as_before() {
    let o = Options::default();
    let bodies = [
        cuboid([0.; 3], [2., 3., 4.]),
        cylinder(2., 5.),
        turned(1., 2., 3.),
        sphere(2.),
        torus(5., 1.),
    ];
    let mut before = Vec::new();
    let mut after = Vec::new();
    for b in &bodies {
        let (body, _) = b.body();
        let old = super::prepare_cancellable(&body, &o, &never).unwrap();
        let new = prepare_unless_freeform(&body, &o, &never).unwrap().unwrap();
        assert_eq!(format!("{:?}", old.report), format!("{:?}", new.report));
        before.push(old);
        after.push(new);
    }
    let scene: Vec<Placement> = (0..bodies.len())
        .map(|i| identity(i, [3. * i as f64, 0.5 * i as f64, -(i as f64)]))
        .collect();
    let view = View::new(Vec3::new(0.3, -0.5, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let drawn = |defs: &[Prepared]| {
        let d = hidden_lines(defs, &scene, &view, &o, &never).unwrap();
        format!("{:?} {:?}", d.lines, d.unsupported)
    };
    assert_eq!(drawn(&before), drawn(&after));
}

#[test]
fn a_ball_corner_is_its_labels_sphere_and_needs_its_form() {
    let face = |center: [f64; 3], radius: f64| k::Face {
        surface: k::Surface::BallPatch { center, radius },
        nurbs: None,
        domain: [[0., 1.], [0., 1.]],
        loops: Vec::new(),
        bound: 0.,
    };
    // The sphere is the label's, as it is.
    let sphere = surface::ball_sphere(&face([1., 2., 3.], 2.));
    assert!(matches!(
        sphere,
        Ok(Some(Analytic::Sphere { c, r })) if [c.x, c.y, c.z, r] == [1., 2., 3., 2.]
    ));
    // Its parameters are its form's: without one there is no chart.
    assert!(matches!(
        S3::of_face(&face([1., 2., 3.], 2.)),
        Err(HlrError::Invalid("ball patch without its form"))
    ));
    // A sphere that is no sphere is refused with its reason.
    for (center, radius) in [
        ([f64::NAN, 0., 0.], 1.),
        ([0., f64::INFINITY, 0.], 1.),
        ([0.; 3], 0.),
        ([0.; 3], -1.),
        ([0.; 3], f64::NAN),
        ([0.; 3], f64::INFINITY),
    ] {
        assert!(matches!(
            surface::ball_sphere(&face(center, radius)),
            Err(HlrError::Invalid("ball patch sphere"))
        ));
    }
    // Every other face has no ball sphere.
    let plane = k::Face {
        surface: k::Surface::Plane {
            origin: [0.; 3],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        },
        nurbs: None,
        domain: [[0., 1.], [0., 1.]],
        loops: Vec::new(),
        bound: 0.,
    };
    assert!(matches!(surface::ball_sphere(&plane), Ok(None)));
}

#[test]
fn placement_grid_matches_linear_scan_on_many_body_scene() {
    // 81 small boxes on a 9x9 grid at two depths plus 1 large plate behind them (spanning all
    // 10x10 = 100 grid cells > 64, exercising both `buckets` and `large` in `ScreenGrid`).
    // Both solids are symmetric about the origin so `def.offset == Vec3::ZERO`.
    let unit = prepare(&cuboid([-3., -3., -2.], [3., 3., 2.]), &Options::default()).unwrap();
    let plate = prepare(
        &cuboid([-100., -100., -1.], [100., 100., 1.]),
        &Options::default(),
    )
    .unwrap();
    let defs = [unit, plate];
    let mut scene = Vec::new();
    for row in 0..9 {
        for col in 0..9 {
            let z = if (row + col) % 2 == 0 { 0. } else { -8. };
            scene.push(identity(
                0,
                [col as f64 * 20. - 80., row as f64 * 20. - 80., z],
            ));
        }
    }
    scene.push(identity(1, [0., 0., -20.]));
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let opts = Options::default();
    let ctx_indexed = super::context(&defs, &scene, &view, &opts, &never, &Serial).unwrap();
    let index = ctx_indexed.placement_index.as_ref().unwrap();
    assert_eq!(index.large, [81]);
    let mut ctx_linear = super::context(&defs, &scene, &view, &opts, &never, &Serial).unwrap();
    ctx_linear.placement_index = None;

    for z in [-15., -25.] {
        for i in 0..12 {
            for j in 0..10 {
                let p = Vec3::new(-95. + i as f64 * 17.5, -95. + j as f64 * 21.0, z);
                let (mut t1, mut t2) = (RayTests::default(), RayTests::default());
                let a = classify_point_counted(
                    &ctx_indexed,
                    81,
                    &[],
                    [ctx_indexed.eps_own, 0.],
                    p,
                    &mut t1,
                );
                let b = classify_point_counted(
                    &ctx_linear,
                    81,
                    &[],
                    [ctx_linear.eps_own, 0.],
                    p,
                    &mut t2,
                );
                assert_eq!(a, b, "mismatch at {p:?}");
            }
        }
    }
    let drawing = hidden_lines(&defs, &scene, &view, &opts, &never).unwrap();
    assert!(!drawing.lines.is_empty());
}

/// A crowded cell of the crossing grid finds its pairs through a finer grid of its own
/// (SolidCraft #25781): small circles cut into hundreds of chords, some crossing others and some
/// crossed by long lines, far more chords to a cell than `CROWDED`. The finer grid finds the
/// crossings that testing every pair of every cell finds, to the bit and in the same order, with
/// a small part of the tests.
#[test]
fn a_crowded_cell_finds_what_testing_every_pair_finds() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene = [identity(0, [0.; 3])];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [def];
    let ctx = context(&defs, &scene, &view, &Options::default(), &never).unwrap();
    let tau = std::f64::consts::TAU;
    let (r, chords) = (0.3, 400usize);
    // Two circles to a place, the second 0.2 across from the first, so they cross twice.
    let mut curves: Vec<C3> = (0..36)
        .flat_map(|k| {
            let at = Vec3::new((k % 6) as f64 * 10., (k / 6) as f64 * 10., 0.);
            [at, at + Vec3::new(0.2, 0.05, 0.)]
        })
        .map(|o| C3::Arc {
            o,
            x: Vec3::new(1., 0., 0.),
            y: Vec3::new(0., 1., 0.),
            r: [r, r],
            range: [0., tau],
        })
        .collect();
    // A line through each row of circles, off their centres.
    curves.extend((0..6).map(|row| C3::Line {
        a: Vec3::new(-5., row as f64 * 10. + 0.11, 0.),
        b: Vec3::new(55., row as f64 * 10. + 0.17, 0.),
    }));
    let sag = r * (1. - det::cos(0.5 * tau / chords as f64));
    let tracks = || -> Vec<Track> {
        curves
            .iter()
            .map(|curve| {
                let (n, range, sag) = match curve {
                    C3::Line { .. } => (1, [0., 1.], 0.),
                    _ => (chords, [0., tau], sag),
                };
                Track {
                    placement: 0,
                    curve,
                    range,
                    source: Source::Edge {
                        edge: 0,
                        tangent: false,
                    },
                    acc: CurveAccuracy::Analytic,
                    own: Vec::new(),
                    bound: 0.,
                    own_eps: 1e-6,
                    own_tol: 0.,
                    behind: Vec::new(),
                    samples: (0..=n)
                        .map(|k| range[0] + (range[1] - range[0]) * k as f64 / n as f64)
                        .map(|t| (t, view.screen(curve.at(t))))
                        .collect(),
                    sags: vec![sag; n],
                    splits: Vec::new(),
                }
            })
            .collect()
    };
    let (mut fine, mut every) = (tracks(), tracks());
    let (found, tests) = crossings_past(&mut fine, &ctx, CROWDED, false).unwrap();
    let (found_every, tests_every) = crossings_past(&mut every, &ctx, usize::MAX, false).unwrap();
    // Each pair of circles crosses twice and each line crosses the twelve circles of its row
    // twice: 216 places, some of them at a chord's end and so met by both chords there.
    assert!(
        found >= 216 && found == found_every,
        "{found} {found_every}"
    );
    let splits = |tracks: &[Track]| -> Vec<Vec<u64>> {
        tracks
            .iter()
            .map(|t| t.splits.iter().map(|s| s.to_bits()).collect())
            .collect()
    };
    assert_eq!(splits(&fine), splits(&every));
    assert!(tests * 5 < tests_every, "{tests} of {tests_every}");
}

/// Chords too long for a crowded cell's finer grid leave it out (SolidCraft #26049): 200 lines
/// lying on each other across most of one cell would each cover most of its finer cells, so the
/// cell tests every pair, as it always did, and finds the same. The finer grid's room is bounded
/// by the chords it holds.
#[test]
fn chords_long_for_the_finer_grid_are_tested_as_before() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene = [identity(0, [0.; 3])];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [def];
    let ctx = context(&defs, &scene, &view, &Options::default(), &never).unwrap();
    // One line sets the scene's extent, so the others all lie in the grid's first cell.
    let mut curves = vec![C3::Line {
        a: Vec3::ZERO,
        b: Vec3::new(20., 20., 0.),
    }];
    curves.extend((0..200).map(|_| C3::Line {
        a: Vec3::new(0.1, 0.1, 0.),
        b: Vec3::new(0.9, 0.9, 0.),
    }));
    let tracks = || -> Vec<Track> {
        curves
            .iter()
            .map(|curve| Track {
                placement: 0,
                curve,
                range: [0., 1.],
                source: Source::Edge {
                    edge: 0,
                    tangent: false,
                },
                acc: CurveAccuracy::Analytic,
                own: Vec::new(),
                bound: 0.,
                own_eps: 1e-6,
                own_tol: 0.,
                behind: Vec::new(),
                samples: vec![
                    (0., view.screen(curve.at(0.))),
                    (1., view.screen(curve.at(1.))),
                ],
                sags: vec![0.],
                splits: Vec::new(),
            })
            .collect()
    };
    let (mut fine, mut every) = (tracks(), tracks());
    let found = crossings_past(&mut fine, &ctx, CROWDED, false).unwrap();
    assert_eq!(
        found,
        crossings_past(&mut every, &ctx, usize::MAX, false).unwrap()
    );
    // Every pair of the 201 lines, once.
    assert_eq!(found.1, 201 * 200 / 2);
    let splits = |tracks: &[Track]| -> Vec<Vec<u64>> {
        tracks
            .iter()
            .map(|t| t.splits.iter().map(|s| s.to_bits()).collect())
            .collect()
    };
    assert_eq!(splits(&fine), splits(&every));
}

/// Curves that lie on each other are not tested against each other (SolidCraft #26049's limit):
/// thirty circles in one place, as a part stacked thirty deep shows them along its axis, with
/// two lines across them and a circle that crosses them. Every circle is split where the lines
/// and the other circle cross it, at the same parameters to the bit as when every pair of chords
/// is tested; what that testing adds is splits at the circles' own ends, where they close, which
/// cut nothing. The tests are a small part.
#[test]
fn curves_lying_on_each_other_are_split_as_one_curve_is() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene = [identity(0, [0.; 3])];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [def];
    let ctx = context(&defs, &scene, &view, &Options::default(), &never).unwrap();
    let tau = std::f64::consts::TAU;
    let (r, chords) = (5., 300usize);
    let circle = |o: Vec3| C3::Arc {
        o,
        x: Vec3::new(1., 0., 0.),
        y: Vec3::new(0., 1., 0.),
        r: [r, r],
        range: [0., tau],
    };
    let mut curves: Vec<C3> = (0..30).map(|_| circle(Vec3::ZERO)).collect();
    curves.push(circle(Vec3::new(6., 1., 0.)));
    curves.push(C3::Line {
        a: Vec3::new(-8., -1.3, 0.),
        b: Vec3::new(9., 2.1, 0.),
    });
    curves.push(C3::Line {
        a: Vec3::new(-7., 3.7, 0.),
        b: Vec3::new(8., -4.4, 0.),
    });
    let sag = r * (1. - det::cos(0.5 * tau / chords as f64));
    let tracks = || -> Vec<Track> {
        curves
            .iter()
            .map(|curve| {
                let (n, range, sag) = match curve {
                    C3::Line { .. } => (1, [0., 1.], 0.),
                    _ => (chords, [0., tau], sag),
                };
                Track {
                    placement: 0,
                    curve,
                    range,
                    source: Source::Edge {
                        edge: 0,
                        tangent: false,
                    },
                    acc: CurveAccuracy::Analytic,
                    own: Vec::new(),
                    bound: 0.,
                    own_eps: 1e-6,
                    own_tol: 0.,
                    behind: Vec::new(),
                    samples: (0..=n)
                        .map(|k| range[0] + (range[1] - range[0]) * k as f64 / n as f64)
                        .map(|t| (t, view.screen(curve.at(t))))
                        .collect(),
                    sags: vec![sag; n],
                    splits: Vec::new(),
                }
            })
            .collect()
    };
    let (mut grouped, mut every) = (tracks(), tracks());
    let (_, tests) = crossings_past(&mut grouped, &ctx, CROWDED, true).unwrap();
    let (_, tests_every) = crossings_past(&mut every, &ctx, CROWDED, false).unwrap();
    // A track's splits in order, without those at its own ends.
    let inner = |t: &Track| -> Vec<u64> {
        let mut splits: Vec<f64> = t
            .splits
            .iter()
            .copied()
            .filter(|s| *s != t.range[0] && *s != t.range[1])
            .collect();
        splits.sort_by(f64::total_cmp);
        splits.iter().map(|s| s.to_bits()).collect()
    };
    for (g, e) in grouped.iter().zip(&every) {
        assert_eq!(inner(g), inner(e));
    }
    // Each of the thirty circles is crossed twice by each line and twice by the other circle.
    assert!(
        grouped.iter().take(30).all(|t| inner(t).len() == 6),
        "{:?}",
        inner(&grouped[0])
    );
    assert!(tests * 20 < tests_every, "{tests} of {tests_every}");
}

/// The pair budget counts what the search lists, the chords it then leaves out too (SolidCraft
/// #26230): 40,000 short lines in two groups that lie on each other, in two places of one cell.
/// Every line of one group would list every later line of the other before leaving it out,
/// about 800 million places for no pair tested, and the budget refuses it before the search.
#[test]
fn the_pair_budget_counts_the_places_listed() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene = [identity(0, [0.; 3])];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [def];
    let ctx = context(&defs, &scene, &view, &Options::default(), &never).unwrap();
    // One line sets the scene's extent; the two groups lie in the grid's first cell.
    let mut curves = vec![C3::Line {
        a: Vec3::ZERO,
        b: Vec3::new(40., 40., 0.),
    }];
    for at in [0.01, 0.03] {
        curves.extend((0..20_000).map(|_| C3::Line {
            a: Vec3::new(at, 0.01, 0.),
            b: Vec3::new(at + 0.001, 0.011, 0.),
        }));
    }
    let mut tracks: Vec<Track> = curves
        .iter()
        .map(|curve| Track {
            placement: 0,
            curve,
            range: [0., 1.],
            source: Source::Edge {
                edge: 0,
                tangent: false,
            },
            acc: CurveAccuracy::Analytic,
            own: Vec::new(),
            bound: 0.,
            own_eps: 1e-6,
            own_tol: 0.,
            behind: Vec::new(),
            samples: vec![
                (0., view.screen(curve.at(0.))),
                (1., view.screen(curve.at(1.))),
            ],
            sags: vec![0.],
            splits: Vec::new(),
        })
        .collect();
    assert!(matches!(
        crossings(&mut tracks, &ctx, &[]),
        Err(HlrError::Budget("crossing pair"))
    ));
}

/// What the crossing search tests on shapes that crowd its grid (SolidCraft #25781): a plate of
/// 256 holes seen from the top, where each hole's two rims lie on each other, and 64 pins seen
/// from the side, eight behind each other. Before a crowded cell had a grid of its own these
/// tested 8,180,260 and 15,077,952 pairs of chords, for the same pieces.
#[test]
fn small_curved_features_do_not_test_every_pair_of_their_chords() {
    let top = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let side = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let plate = [prepare(&holed_plate(16, 10., 3., 2.), &Options::default()).unwrap()];
    let d = hidden_lines(
        &plate,
        &[identity(0, [0.; 3])],
        &top,
        &Options::default(),
        &never,
    )
    .unwrap();
    // Each of the 512 rims and the 12 edges of the block is one piece.
    assert_eq!(d.lines.iter().map(|l| l.pieces.len()).sum::<usize>(), 524);
    assert!(
        d.stats.crossing_tests < 5_500_000,
        "{}",
        d.stats.crossing_tests
    );
    let pin = [prepare(&cylinder(1.5, 12.), &Options::default()).unwrap()];
    let pins: Vec<Placement> = (0..64)
        .map(|k| identity(0, [(k % 8) as f64 * 10., (k / 8) as f64 * 10., 0.]))
        .collect();
    let d = hidden_lines(&pin, &pins, &side, &Options::default(), &never).unwrap();
    assert!(
        d.stats.crossing_tests < 4_500_000,
        "{}",
        d.stats.crossing_tests
    );
}

/// A survey, not a check: what the crossing search does on shapes built to crowd its grid, as
/// counts (bodies, curves, pairs of chords tested, crossings found, pieces) and times. Run it when
/// changing the search:
/// `cargo test --release -p solidcore-kernel --lib survey_of_shapes -- --ignored --nocapture`.
/// The blocks are the control: straight edges, where the tests stay near the crossings.
#[test]
#[ignore = "a survey that prints counts, not a check"]
fn survey_of_shapes_that_crowd_the_crossing_grid() {
    let iso = View::new(Vec3::new(-1., -1., -1.), Vec3::new(0., 0., 1.)).unwrap();
    let top = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let side = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let skew = View::new(Vec3::new(-0.3, 1., -0.2), Vec3::new(0., 0., 1.)).unwrap();
    let run = |name: &str, defs: &[Prepared], scene: &[Placement], view: &View| {
        let started = std::time::Instant::now();
        match hidden_lines(defs, scene, view, &Options::default(), &never) {
            Ok(d) => println!(
                "SURVEY {name}: bodies {} tracks {} crossing_tests {} crossings {} pieces {} crossing_ms {:.0} total_ms {:.0}",
                scene.len(), d.stats.tracks, d.stats.crossing_tests, d.stats.crossings, d.stats.pieces, d.stats.phase_ms[1], started.elapsed().as_secs_f64() * 1000.
            ),
            Err(e) => println!("SURVEY {name}: {e}"),
        }
    };
    let grid = |n: usize, pitch: f64| -> Vec<Placement> {
        (0..n * n)
            .map(|k| identity(0, [(k % n) as f64 * pitch, (k / n) as f64 * pitch, 0.]))
            .collect()
    };
    for n in [8usize, 16, 32, 64] {
        let plate = [prepare(&holed_plate(n, 10., 3., 2.), &Options::default()).unwrap()];
        run(
            &format!("perforated plate {n}x{n}, top"),
            &plate,
            &[identity(0, [0.; 3])],
            &top,
        );
        run(
            &format!("perforated plate {n}x{n}, iso"),
            &plate,
            &[identity(0, [0.; 3])],
            &iso,
        );
    }
    for n in [8usize, 16, 32] {
        let pin = [prepare(&cylinder(1.5, 12.), &Options::default()).unwrap()];
        run(&format!("pins {n}x{n}, iso"), &pin, &grid(n, 10.), &iso);
        run(&format!("pins {n}x{n}, side"), &pin, &grid(n, 10.), &side);
        run(&format!("pins {n}x{n}, skew"), &pin, &grid(n, 10.), &skew);
        let ball = [prepare(&sphere(2.), &Options::default()).unwrap()];
        run(&format!("balls {n}x{n}, skew"), &ball, &grid(n, 10.), &skew);
        let block = [prepare(&cuboid([0.; 3], [4., 4., 4.]), &Options::default()).unwrap()];
        run(
            &format!("blocks {n}x{n}, skew (lines only)"),
            &block,
            &grid(n, 10.),
            &skew,
        );
    }
    for n in [50usize, 200, 800] {
        let ring = [prepare(&torus(10., 0.4), &Options::default()).unwrap()];
        let stack: Vec<Placement> = (0..n)
            .map(|k| identity(0, [0., 0., k as f64 * 1.0]))
            .collect();
        run(
            &format!("stack of {n} rings, along the axis"),
            &ring,
            &stack,
            &top,
        );
        run(&format!("stack of {n} rings, side"), &ring, &stack, &side);
        run(&format!("stack of {n} rings, skew"), &ring, &stack, &skew);
        let washer = [prepare(&cylinder(6., 0.5), &Options::default()).unwrap()];
        run(
            &format!("stack of {n} discs, along the axis"),
            &washer,
            &stack,
            &top,
        );
        run(&format!("stack of {n} discs, skew"), &washer, &stack, &skew);
    }
}

/// Crowded cells holding stacked collinear spline chords and wide lines spanning cells find the
/// exact same crossings and split order as brute-force pairwise testing (Part of #860).
#[test]
fn crossings_past_with_wide_and_collinear_splines_matches_brute_force() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene = [identity(0, [0.; 3])];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [def];
    let ctx = context(&defs, &scene, &view, &Options::default(), &never).unwrap();
    // 24 identical straight cubic B-spline curves stacked along Z (adjacent chords touch and
    // are collinear, exercising the sub-chord cache and AABB filter) plus wide crossing lines.
    let mut curves: Vec<C3> = (0..24)
        .map(|k| {
            let z = k as f64 * 2.0;
            let pts = [
                [0., 0., z, 1.],
                [20. / 3., 0., z, 1.],
                [40. / 3., 0., z, 1.],
                [20., 0., z, 1.],
            ]
            .to_vec();
            let knots = vec![0., 0., 0., 0., 1., 1., 1., 1.];
            C3::bounded(
                &crate::eval::Curve::RationalSpline {
                    knots,
                    homogeneous: pts,
                },
                [0., 1.],
            )
            .unwrap()
        })
        .collect();
    // Wide lines crossing all 24 splines across cell boundaries.
    for x in [2.5, 10.0, 17.5] {
        curves.push(C3::Line {
            a: Vec3::new(x, -20., 0.),
            b: Vec3::new(x, 20., 0.),
        });
    }
    let make_tracks = || -> Vec<Track> {
        curves
            .iter()
            .map(|curve| {
                let mut t = Track {
                    placement: 0,
                    curve,
                    range: curve.domain(),
                    source: Source::Edge {
                        edge: 0,
                        tangent: false,
                    },
                    acc: CurveAccuracy::Analytic,
                    own: Vec::new(),
                    bound: 0.,
                    own_eps: 1e-6,
                    own_tol: 0.,
                    behind: Vec::new(),
                    samples: Vec::new(),
                    sags: Vec::new(),
                    splits: Vec::new(),
                };
                let (samples, sags) = screen_samples(&t, &ctx).unwrap();
                t.samples = samples;
                t.sags = sags;
                t
            })
            .collect()
    };
    let (mut fine, mut every) = (make_tracks(), make_tracks());
    let (found, _) = crossings_past(&mut fine, &ctx, CROWDED, false).unwrap();
    let (found_every, _) = crossings_past(&mut every, &ctx, usize::MAX, false).unwrap();
    assert_eq!(found, found_every);
    assert!(
        found >= 24 * 3,
        "expected crossings with all 3 lines: {found}"
    );
    let splits = |tracks: &[Track]| -> Vec<Vec<u64>> {
        tracks
            .iter()
            .map(|t| t.splits.iter().map(|s| s.to_bits()).collect())
            .collect()
    };
    assert_eq!(splits(&fine), splits(&every));
}

/// `Trim::contains` with horizontal-only boundary loops (as on a sphere cap) and out-of-range `v`
/// coordinates skips horizontal segments without changing classification (Part of #860).
#[test]
fn trim_contains_skips_horizontal_segments_without_changing_parity() {
    let def = prepare(&cylinder(4., 10.), &Options::default()).unwrap();
    let cyl = def
        .faces
        .iter()
        .find(|f| matches!(f.analytic, Analytic::Cylinder { .. }))
        .unwrap();
    let (uv_lo, uv_hi) = cyl.trim.uv_bounds().unwrap();
    let v_mid = 0.5 * (uv_lo[1] + uv_hi[1]);
    let v_span = (uv_hi[1] - uv_lo[1]).max(1.0);
    // Points inside the cylinder height range, and above/below its horizontal rims.
    for u in [0.0, 1.0, std::f64::consts::PI, 5.5] {
        assert_eq!(cyl.trim.contains([u, v_mid]), Some(true));
        assert_eq!(cyl.trim.contains([u, uv_lo[1] - v_span]), Some(false));
        assert_eq!(cyl.trim.contains([u, uv_hi[1] + v_span]), Some(false));
    }
}

/// A spline profile turned a whole turn about Z into one rational patch, as a revolve makes
/// it: rows of nine-point rational circles (the angle) over a cubic Bézier profile from a pole
/// at the origin to one at `(0, 0, h)` through `(r, 0, h/3)` and `(r, 0, 2h/3)`. Its one face
/// is bounded by its seam alone, the profile at angle 0.
fn lemon(r: f64, h: f64) -> Brep {
    let profile = [[0., 0.], [r, h / 3.], [r, 2. * h / 3.], [0., h]];
    turned_spline(&profile, &[0., 0., 0., 0., 1., 1., 1., 1.], &|p| p, false)
}

/// The cubic B-spline `profile` (radius, height) on `knots` turned a whole turn about Z, every
/// point then moved by `place` (a rotation and translation). Its circles' controls are worked out
/// with sines and cosines, as a revolve works them out, so those on the far side carry rounding.
/// With `swap` u runs along the profile and v round the turn, as SolidCraft's revolve makes it.
fn turned_spline(
    profile: &[[f64; 2]],
    knots: &[f64],
    place: &dyn Fn([f64; 3]) -> [f64; 3],
    swap: bool,
) -> Brep {
    let quarter = std::f64::consts::FRAC_PI_4;
    let ring: Vec<(f64, f64, f64)> = (0..9)
        .map(|k| {
            let (stretch, w) = if k % 2 == 1 {
                (std::f64::consts::SQRT_2, std::f64::consts::FRAC_1_SQRT_2)
            } else {
                (1., 1.)
            };
            let a = quarter * k as f64;
            (stretch * det::cos(a), stretch * det::sin(a), w)
        })
        .collect();
    let homogeneous: Vec<Vec<[f64; 4]>> = ring
        .iter()
        .map(|&(cx, cy, w)| {
            profile
                .iter()
                .map(|&[rho, z]| {
                    let [x, y, z] = place([cx * rho, cy * rho, z]);
                    [x * w, y * w, z * w, w]
                })
                .collect()
        })
        .collect();
    let seam = Edge {
        vertices: [0, 1],
        curve: Curve::Spline {
            knots: knots.to_vec(),
            points: profile
                .iter()
                .map(|&[rho, z]| place([rho, 0., z]))
                .collect(),
        },
    };
    let ring_knots = vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.];
    let surface = if swap {
        let transposed = (0..profile.len())
            .map(|j| homogeneous.iter().map(|row| row[j]).collect())
            .collect();
        Surface::RationalSpline {
            u_knots: knots.to_vec(),
            v_knots: ring_knots,
            homogeneous: transposed,
        }
    } else {
        Surface::RationalSpline {
            u_knots: ring_knots,
            v_knots: knots.to_vec(),
            homogeneous,
        }
    };
    let ends = |k: usize| {
        profile
            .get(k)
            .map_or([0.; 3], |&[rho, z]| place([rho, 0., z]))
    };
    Brep {
        shells: vec![Shell {
            vertices: vec![ends(0), ends(profile.len() - 1)],
            edges: vec![seam],
            faces: vec![Face {
                loops: vec![vec![uses(0, true), uses(0, false)]],
                surface,
                forward: true,
            }],
        }],
    }
}

/// A revolved spline patch closed around its axis, charted as a revolution: its silhouettes
/// seen square to the axis are the profile and its mirror image, traced along the profile,
/// though one runs along the seam, where a grid over the patch finds none (#27331).
#[test]
fn a_revolved_spline_patch_is_charted_as_a_revolution_with_its_profile_as_silhouettes() {
    let (r, h) = (10., 40.);
    let def = prepare(&lemon(r, h), &Options::default()).unwrap();
    assert_eq!(def.report.freeform_faces, vec![0], "{:?}", def.report);
    // Seen along Y, square to the axis: the outline in the XZ plane.
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let opts = Options {
        freeform: true,
        ..Options::default()
    };
    let sils = silhouettes(&def, &identity(0, [0.; 3]), &view, &opts).unwrap();
    assert_eq!(sils.len(), 2, "{sils:?}");
    // The profile's radius at height z: the Bézier through (0, r, r, 0) over t, z = h t.
    let radius = |z: f64| {
        let t = z / h;
        3. * r * t * (1. - t)
    };
    for s in &sils {
        assert!(s.points.len() > 100, "{}", s.points.len());
        let mut widest = 0f64;
        for p in &s.points {
            let (x, z) = (p[0].abs(), p[1]);
            widest = widest.max(x);
            assert!((x - radius(z)).abs() <= 1e-6 * h, "{p:?}");
        }
        assert!((widest - 0.75 * r).abs() <= 1e-6 * h, "{widest}");
        // Exactly the profile turned onto the outline: its own control points, (0, 0), (r, h/3),
        // (r, 2h/3), (0, h), in the XZ plane on one side of the axis, over the whole profile.
        let exact = s.spline.as_ref().expect("an exact silhouette");
        // In the spline's own order (a swap of two controls would change the curve), from its
        // start at the bottom, with the profile's knots.
        let pts: Vec<[f64; 3]> = exact
            .homogeneous
            .iter()
            .map(|q| [q[0] / q[3], q[1] / q[3], q[2] / q[3]])
            .collect();
        assert_eq!(exact.knots, [0., 0., 0., 0., 1., 1., 1., 1.], "{exact:?}");
        let want = [[0., 0.], [r, h / 3.], [r, 2. * h / 3.], [0., h]];
        assert_eq!(pts.len(), want.len(), "{pts:?}");
        let side = pts
            .iter()
            .map(|q| q[0])
            .fold(0., |m: f64, x| if x.abs() > m.abs() { x } else { m });
        for (q, w) in pts.iter().zip(want) {
            assert!(
                (q[0] - side.signum() * w[0]).abs() <= 1e-12 * h
                    && q[1].abs() <= 1e-12 * h
                    && (q[2] - w[1]).abs() <= 1e-12 * h,
                "{pts:?}"
            );
        }
        assert_eq!(exact.range, [0., 1.], "{exact:?}");
        let ends: Vec<f64> = exact.ends.iter().map(|e| e[2]).collect();
        assert!(
            ends.iter().any(|z| z.abs() <= 1e-12 * h)
                && ends.iter().any(|z| (z - h).abs() <= 1e-12 * h),
            "{ends:?}"
        );
    }
    let sides: Vec<f64> = sils
        .iter()
        .filter_map(|s| s.spline.as_ref())
        .map(|e| e.homogeneous[1][0].signum())
        .collect();
    assert!(sides.contains(&1.) && sides.contains(&-1.), "{sides:?}");
}

/// A long revolved spline about X, its profile in the XZ plane and u along the profile, as
/// SolidCraft revolves a fuselage: the sphere through four of its grid points, on its seam, on
/// the far side and at a pole, which lie in one plane but for rounding, is kilometres across,
/// and every point lay on it within that rounding: the patch was taken for a sphere and its box
/// overflowed the scene (#27331). It is free-form, and has its two silhouettes.
#[test]
fn a_long_revolved_spline_patch_is_no_huge_sphere() {
    let (r, h, n) = (21., 190., 20usize);
    let profile: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let t = i as f64 / (n - 1) as f64;
            [
                r * det::sin(std::f64::consts::PI * t) * (1. - 0.4 * t),
                h * t,
            ]
        })
        .collect();
    let mut knots = vec![0.; 4];
    knots.extend((1..n - 3).map(|i| i as f64 / (n - 3) as f64));
    knots.extend([1.; 4]);
    // Z onto X, the axis along X, then turned 0.12 about it and moved 0.37 along it: a
    // placement whose rounding makes the sphere (found by trying placements).
    let (c, s) = (det::cos(0.12), det::sin(0.12));
    let place = |p: [f64; 3]| [p[2] + 0.37, -c * p[1] - s * p[0], -s * p[1] + c * p[0]];
    let def = prepare(
        &turned_spline(&profile, &knots, &place, true),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(def.report.freeform_faces, vec![0], "{:?}", def.report);
    assert!(
        !def.report.surfaces.contains_key("sphere"),
        "{:?}",
        def.report
    );
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let opts = Options {
        freeform: true,
        ..Options::default()
    };
    let sils = silhouettes(&def, &identity(0, [0.; 3]), &view, &opts).unwrap();
    assert_eq!(sils.len(), 2, "{sils:?}");
}

/// A net is one turn of its profile only if every row is turned the same way: a row
/// reparameterised along its own circle (its weights times c^k, the same circle run at another
/// speed) still passes as a circle about the axis, but blends with its neighbours at other angles,
/// so the patch is no revolution between its rows (#27334 review). So is a row whose start is
/// turned off the others' half-plane, a net off by less than the 1e-9 once allowed, and a net
/// whose rows all share one ring that is not quite a circle.
#[test]
fn a_net_with_one_row_turned_differently_is_no_revolution() {
    let quarter = std::f64::consts::FRAC_PI_4;
    let ring: Vec<(f64, f64, f64)> = (0..9)
        .map(|k| {
            let (stretch, w) = if k % 2 == 1 {
                (std::f64::consts::SQRT_2, std::f64::consts::FRAC_1_SQRT_2)
            } else {
                (1., 1.)
            };
            let a = quarter * k as f64;
            (stretch * det::cos(a), stretch * det::sin(a), w)
        })
        .collect();
    let profile = [[0., 0.], [10., 10.], [10., 20.], [0., 30.]];
    let rows = |change: &dyn Fn(usize, usize, [f64; 4]) -> [f64; 4]| -> Vec<Vec<[f64; 4]>> {
        profile
            .iter()
            .enumerate()
            .map(|(m, &[rho, z])| {
                ring.iter()
                    .enumerate()
                    .map(|(k, &(cx, cy, w))| change(m, k, [cx * rho * w, cy * rho * w, z * w, w]))
                    .collect()
            })
            .collect()
    };
    let (o, a) = (Vec3::new(0., 0., 0.), Vec3::new(0., 0., 1.));
    let knots = [0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.];
    let one_turn = |rows: &[Vec<[f64; 4]>]| surface::one_turn(rows, &knots, o, a).is_some();
    assert!(one_turn(&rows(&|_, _, q| q)));
    // Row 1 run at another speed round the same circle.
    let faster = rows(&|m, k, q| {
        let c = if m == 1 {
            (0..k).fold(1., |c, _| c * 1.3)
        } else {
            1.
        };
        q.map(|x| x * c)
    });
    assert!(!one_turn(&faster));
    // Row 2 started a little further round.
    let (c, s) = (det::cos(0.1), det::sin(0.1));
    let turned = rows(&|m, _, [x, y, z, w]| {
        if m == 2 {
            [x * c - y * s, x * s + y * c, z, w]
        } else {
            [x, y, z, w]
        }
    });
    assert!(!one_turn(&turned));
    // Off by far less than the 1e-9 the check once allowed, but by more than the rounding: one
    // weight 1e-10 heavier (its point kept), and one control 1e-11 of the net's size aside.
    let heavier = rows(&|m, k, q| {
        if (m, k) == (1, 1) {
            q.map(|x| x * (1. + 1e-10))
        } else {
            q
        }
    });
    assert!(!one_turn(&heavier));
    let aside = rows(&|m, k, [x, y, z, w]| {
        if (m, k) == (2, 3) {
            [x, y, z + 30e-11 * w, w]
        } else {
            [x, y, z, w]
        }
    });
    assert!(!one_turn(&aside));
    // Every row turned alike, but round a ring whose first middle control sits 1e-10 further
    // out: the rows agree with each other, yet none is a circle (#27334 review).
    let swerved = rows(&|_, k, [x, y, z, w]| {
        if k == 1 {
            [x * (1. + 1e-10), y * (1. + 1e-10), z, w]
        } else {
            [x, y, z, w]
        }
    });
    assert!(!one_turn(&swerved));
}

/// A profile is the silhouette turned only when it lies in its meridian half-plane to the
/// rounding: a line turned about the axis is, a line whose ends lie in planes 5e-7 apart on a
/// 1e6 long profile is not, though that is within 1e-12 of its size, and neither decision
/// depends on where along the axis its point is given, or how far along it the whole profile
/// lies (#27334 review).
#[test]
fn a_profile_leaving_its_meridian_by_more_than_the_rounding_is_not_turned_as_the_silhouette() {
    use super::curve::C3;
    let rev = |z: f64, a: Vec3, b: Vec3| {
        surface::Rev::new(
            Vec3::new(0., 0., z),
            Vec3::new(0., 0., 1.),
            None,
            C3::Line { a, b },
            [0., std::f64::consts::TAU],
        )
        .unwrap()
    };
    let (c, s) = (det::cos(0.3), det::sin(0.3));
    let turned = |x: f64, z: f64| Vec3::new(x * c, x * s, z);
    // The same decisions wherever the axis's own point lies along it, even 1e15 away.
    for z in [0., 1e15] {
        let on = rev(z, turned(5., 0.), turned(20., 1e6));
        assert!(on.meridian_angle().is_some(), "{z}");
        let off = rev(z, Vec3::new(5e-7, 0., 0.), Vec3::new(0., 1e-6, 1e6));
        assert!(off.meridian_angle().is_none(), "{z}");
        let off = rev(z, Vec3::new(5., 0., 0.), Vec3::new(0., 10., 30.));
        assert!(off.meridian_angle().is_none(), "{z}");
    }
    // The whole profile translated far along the axis: its coordinates across the axis stay
    // exact, so the allowance must not grow with the translation. Seen along Y, the outline then
    // starts at the start's radius 5e-7 and ends at the end's 1e-6; turned as if it were a
    // meridian profile, its start would come out near the axis instead.
    for z in [0., 1e8] {
        let off = rev(z, Vec3::new(5e-7, 0., z), Vec3::new(0., 1e-6, z + 1.));
        assert!(off.meridian_angle().is_none(), "{z}");
        let sils = S3::Rev(Box::new(off)).rev_silhouette(Vec3::new(0., 1., 0.));
        assert_eq!(sils.len(), 2, "{z}");
        for (c, ..) in &sils {
            let [t0, t1] = c.domain();
            let mut ends = [c.at(t0).x.abs(), c.at(t1).x.abs()];
            ends.sort_by(f64::total_cmp);
            let [near, far] = ends;
            assert!(
                (near - 5e-7).abs() <= 1e-12 && (far - 1e-6).abs() <= 1e-12,
                "{z}: {ends:?}"
            );
        }
    }
}

/// A tube whose side is the cubic B-spline `profile` (radius, height) on `knots` turned a whole
/// turn about Z as one rational patch, bounded by the circles at the profile's two ends and the
/// seam. `quarter` turns it a quarter turn instead (from +X to +Y), bounded by the profile there.
fn spline_tube(profile: &[[f64; 2]], knots: &[f64], quarter: bool) -> Brep {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let ring: Vec<(f64, f64, f64)> = if quarter {
        vec![(1., 0., 1.), (1., 1., h), (0., 1., 1.)]
    } else {
        let quarter = std::f64::consts::FRAC_PI_4;
        (0..9)
            .map(|k| {
                let (stretch, w) = if k % 2 == 1 {
                    (std::f64::consts::SQRT_2, h)
                } else {
                    (1., 1.)
                };
                let a = quarter * k as f64;
                (stretch * det::cos(a), stretch * det::sin(a), w)
            })
            .collect()
    };
    let homogeneous: Vec<Vec<[f64; 4]>> = ring
        .iter()
        .map(|&(cx, cy, w)| {
            profile
                .iter()
                .map(|&[rho, z]| [cx * rho * w, cy * rho * w, z * w, w])
                .collect()
        })
        .collect();
    let ring_knots = if quarter {
        vec![0., 0., 0., 1., 1., 1.]
    } else {
        vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.]
    };
    let side = |turn: fn([f64; 3]) -> [f64; 3]| Curve::Spline {
        knots: knots.to_vec(),
        points: profile.iter().map(|&[rho, z]| turn([rho, 0., z])).collect(),
    };
    // The profile's own ends, where its knots leave it (they need not be its end controls).
    let curve = curve::spline(
        knots,
        profile.iter().map(|&[rho, z]| [rho, 0., z, 1.]).collect(),
    )
    .unwrap();
    let [t0, t1] = curve.domain();
    let (p0, p1) = (curve.at(t0), curve.at(t1));
    let surface = Surface::RationalSpline {
        u_knots: ring_knots,
        v_knots: knots.to_vec(),
        homogeneous,
    };
    let (vertices, edges, loops) = if quarter {
        let turn = |p: [f64; 3]| [-p[1], p[0], p[2]];
        let at = |p: Vec3, turned: bool| {
            if turned {
                [0., p.x, p.z]
            } else {
                [p.x, 0., p.z]
            }
        };
        let arc = |p: Vec3, v: [u32; 2]| Edge {
            vertices: v,
            curve: Curve::CircleArc {
                frame: frame_at([0., 0., p.z]),
                radius: p.x,
                angle: [0., std::f64::consts::FRAC_PI_2],
            },
        };
        (
            vec![at(p0, false), at(p1, false), at(p0, true), at(p1, true)],
            vec![
                Edge {
                    vertices: [0, 1],
                    curve: side(|p| p),
                },
                Edge {
                    vertices: [2, 3],
                    curve: side(turn),
                },
                arc(p0, [0, 2]),
                arc(p1, [1, 3]),
            ],
            vec![uses(2, true), uses(1, true), uses(3, false), uses(0, false)],
        )
    } else {
        (
            vec![[p0.x, 0., p0.z], [p1.x, 0., p1.z]],
            vec![
                circle([0., 0., p0.z], p0.x, 0),
                circle([0., 0., p1.z], p1.x, 1),
                Edge {
                    vertices: [0, 1],
                    curve: side(|p| p),
                },
            ],
            vec![uses(0, true), uses(2, true), uses(1, false), uses(2, false)],
        )
    };
    Brep {
        shells: vec![Shell {
            vertices,
            edges,
            faces: vec![Face {
                loops: vec![loops],
                surface,
                forward: true,
            }],
        }],
    }
}

/// A revolved spline whose profile's knots are not clamped: its silhouettes are still traced
/// along the profile, but not exported as splines, as `SilhouetteSpline::knots` is clamped
/// (#27334 review).
#[test]
fn a_revolved_spline_with_unclamped_knots_traces_its_outline_but_exports_no_spline() {
    let profile = [[10., -10.], [12., 0.], [14., 10.], [12., 20.], [10., 30.]];
    let knots = [0., 1., 2., 3., 4., 5., 6., 7., 8.];
    let def = prepare(&spline_tube(&profile, &knots, false), &Options::default()).unwrap();
    assert_eq!(def.report.freeform_faces, vec![0], "{:?}", def.report);
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let opts = Options {
        freeform: true,
        ..Options::default()
    };
    let sils = silhouettes(&def, &identity(0, [0.; 3]), &view, &opts).unwrap();
    assert_eq!(sils.len(), 2, "{sils:?}");
    let curve = curve::spline(
        &knots,
        profile.iter().map(|&[rho, z]| [rho, 0., z, 1.]).collect(),
    )
    .unwrap();
    let [t0, t1] = curve.domain();
    let on: Vec<Vec3> = (0..=4000)
        .map(|i| curve.at(t0 + (t1 - t0) * f64::from(i) / 4000.))
        .collect();
    for s in &sils {
        assert!(s.spline.is_none(), "{:?}", s.spline);
        assert!(s.points.len() > 100, "{}", s.points.len());
        for p in &s.points {
            // On the profile (turned to either side), to the sampling of `on`.
            let near = on
                .iter()
                .map(|q| det::hypot(q.x - p[0].abs(), q.z - p[1]))
                .fold(f64::MAX, f64::min);
            assert!(near <= 1e-2, "{p:?} {near}");
        }
    }
}

/// A revolved spline patch turned a quarter turn is charted as a revolution, but bounded by its
/// own control hull, not by the whole turn's box: left out as free-form, it leaves a bar
/// behind the empty three quarters certainly visible (#27334 review).
#[test]
fn a_quarter_turn_spline_patch_leaves_out_only_its_own_box() {
    let profile = [[10., 0.], [12., 10.], [12., 20.], [10., 30.]];
    let knots = [0., 0., 0., 0., 1., 1., 1., 1.];
    let patch = prepare(&spline_tube(&profile, &knots, true), &Options::default()).unwrap();
    assert_eq!(patch.report.freeform_faces, vec![0], "{:?}", patch.report);
    // A bar below the opposite quarter (x, y < 0), seen from above: inside the whole turn's
    // box, outside the quarter's.
    let bar = prepare(
        &cuboid([-11., -11., -5.], [-3., -3., -3.]),
        &Options::default(),
    )
    .unwrap();
    let view = View::new(Vec3::new(0.01, 0.02, -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [patch, bar];
    let scene = [identity(0, [0.; 3]), identity(1, [0.; 3])];
    let d = hidden_lines(&defs, &scene, &view, &Options::default(), &never).unwrap();
    assert_eq!(d.unsupported.len(), 1, "{:?}", d.unsupported);
    let top: Vec<Visibility> = [2, 3, 6, 7]
        .iter()
        .flat_map(|&e| edge_line(&d, 1, e).pieces.iter().map(|p| p.visibility))
        .collect();
    assert!(top.iter().all(|v| *v == Visibility::Visible), "{top:?}");
}

/// A cylinder seen square to its axis projects its circular end caps edge-on as exact analytic
/// straight lines rather than degenerate collinear conics (#29148), while an oblique view keeps
/// its circular rims as conics.
#[test]
fn edge_on_cylinder_caps_project_as_analytic_lines() {
    let side = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    for phase in [0., std::f64::consts::FRAC_PI_4, 1.1] {
        let def = prepare(&cylinder_phased(15., 900., phase), &Options::default()).unwrap();
        let d = hidden_lines(
            &[def],
            &[identity(0, [0.; 3])],
            &side,
            &Options::default(),
            &never,
        )
        .unwrap();
        let visible: Vec<&Piece> = pieces(&d)
            .filter(|p| p.visibility == Visibility::Visible && !p.covered)
            .collect();
        assert!(!visible.is_empty());
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for p in &visible {
            assert_eq!(p.accuracy, CurveAccuracy::Analytic, "phase {phase}: {p:?}");
            assert!(!p.geometry.is_empty(), "phase {phase}: {p:?}");
            for g in &p.geometry {
                let Seg2::Line { a, b } = *g else {
                    panic!("edge-on cylinder should emit only exact lines, got {g:?}");
                };
                for q in [a, b] {
                    min_x = min_x.min(q.x);
                    max_x = max_x.max(q.x);
                    min_y = min_y.min(q.y);
                    max_y = max_y.max(q.y);
                }
            }
        }
        assert!(
            (min_x + 15.).abs() < 1e-9
                && (max_x - 15.).abs() < 1e-9
                && min_y.abs() < 1e-9
                && (max_y - 900.).abs() < 1e-9,
            "phase {phase}: bounds ({min_x}..{max_x}, {min_y}..{max_y})"
        );
    }
    // Oblique view still emits conic segments for circular rims (true ellipses on screen).
    let def = prepare(&cylinder(15., 900.), &Options::default()).unwrap();
    let oblique = View::new(Vec3::new(0.2, 1., 0.3), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &oblique,
        &Options::default(),
        &never,
    )
    .unwrap();
    assert!(
        pieces(&d)
            .flat_map(|p| p.geometry.iter())
            .any(|g| matches!(g, Seg2::Conic { .. })),
        "oblique circular rims must remain conics"
    );

    // Multi-turn circular edge (`[0, 20π]`) seen edge-on preserves its full 30 mm projected span
    // as exact analytic lines instead of collapsing to a zero-length chord.
    let multi_curve = C3::Arc {
        o: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Y,
        r: [15., 15.],
        range: [0., 20. * std::f64::consts::PI],
    };
    let multi = Track {
        placement: 0,
        curve: &multi_curve,
        range: [0., 20. * std::f64::consts::PI],
        source: Source::Edge {
            edge: 0,
            tangent: false,
        },
        acc: CurveAccuracy::Analytic,
        own: Vec::new(),
        bound: 0.,
        own_eps: 1e-6,
        own_tol: 0.,
        behind: Vec::new(),
        samples: vec![(0., [15., 0.]), (20. * std::f64::consts::PI, [15., 0.])],
        sags: vec![0.],
        splits: Vec::new(),
    };
    let piece = Piece {
        t: [0., 20. * std::f64::consts::PI],
        visibility: Visibility::Visible,
        covered: false,
        points: vec![[15., 0.], [15., 0.]],
        sag: 0.,
        geometry: Vec::new(),
        accuracy: CurveAccuracy::Analytic,
    };
    let (segs, acc) = piece_geometry(&multi, &piece, &identity(0, [0.; 3]), &side);
    assert_eq!(acc, CurveAccuracy::Analytic);
    let (mut mx0, mut mx1) = (f64::MAX, f64::MIN);
    for g in &segs {
        let Seg2::Line { a, b } = *g else {
            panic!("expected exact line, got {g:?}");
        };
        assert!(a.y.abs() < 1e-12 && b.y.abs() < 1e-12, "{g:?}");
        mx0 = mx0.min(a.x).min(b.x);
        mx1 = mx1.max(a.x).max(b.x);
    }
    assert!(
        (mx0 + 15.).abs() < 1e-9 && (mx1 - 15.).abs() < 1e-9,
        "multi-turn edge-on circle span: {mx0}..{mx1}"
    );
    assert_eq!(
        segs.len(),
        1,
        "full-turn edge-on circle emits one exact span"
    );

    // A full circle or partial arc whose endpoint starts `1e-5` rad before an extremum must emit
    // one clean segment covering its exact projected interval, with no sub-nanometre turning stub.
    for [t0, t1, want_lo, want_hi] in [
        [-1e-5, std::f64::consts::TAU - 1e-5, -15., 15.],
        [-1e-5, std::f64::consts::FRAC_PI_2, 0., 15.],
    ] {
        let curve = C3::Arc {
            o: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Y,
            r: [15., 15.],
            range: [t0, t1],
        };
        let track = Track {
            placement: 0,
            curve: &curve,
            range: [t0, t1],
            source: Source::Edge {
                edge: 0,
                tangent: false,
            },
            acc: CurveAccuracy::Analytic,
            own: Vec::new(),
            bound: 0.,
            own_eps: 1e-6,
            own_tol: 0.,
            behind: Vec::new(),
            samples: Vec::new(),
            sags: Vec::new(),
            splits: Vec::new(),
        };
        let piece = Piece {
            t: [t0, t1],
            visibility: Visibility::Visible,
            covered: false,
            points: Vec::new(),
            sag: 0.,
            geometry: Vec::new(),
            accuracy: CurveAccuracy::Analytic,
        };
        let (segs, acc) = piece_geometry(&track, &piece, &identity(0, [0.; 3]), &side);
        assert_eq!(acc, CurveAccuracy::Analytic);
        let [Seg2::Line { a, b }] = segs.as_slice() else {
            panic!("expected one exact line for [{t0}, {t1}], got {segs:?}");
        };
        let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
        assert!(
            (lo - want_lo).abs() < 1e-9 && (hi - want_hi).abs() < 1e-9,
            "[{t0}, {t1}]: got {lo}..{hi}, want {want_lo}..{want_hi}"
        );
    }
}

/// The uncovered pieces of each end circle of `body` (edges 0 and 1, at z = 0 and z = `h`), seen
/// along `dir` with up +Z: what is drawn of each rim.
fn drawn_rims(body: &Brep, dir: Vec3) -> Vec<(usize, Vec<Piece>)> {
    let opts = Options {
        threads: 1,
        ..Options::default()
    };
    let view = View::new(dir, Vec3::new(0., 0., 1.)).unwrap();
    let def = prepare(body, &opts).unwrap();
    let d = hidden_lines(
        std::slice::from_ref(&def),
        &[identity(0, [0.; 3])],
        &view,
        &opts,
        &never,
    )
    .unwrap();
    [0, 1]
        .into_iter()
        .map(|edge| {
            let line = edge_line(&d, 0, edge);
            (
                edge,
                line.pieces.iter().filter(|p| !p.covered).cloned().collect(),
            )
        })
        .collect()
}

/// The four side views and the phases of the circles' start: the app's 35.1 degrees (#19078) and
/// others on either side of each fold.
const EDGE_ON_VIEWS: [[f64; 3]; 4] = [[1., 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.]];
const EDGE_ON_PHASES: [f64; 5] = [0.3, 0.6131, 2.0, 3.5, 4.0];

#[test]
fn an_edge_on_circle_is_one_line_wherever_its_seam_is() {
    // Seen side-on, a circle is a straight line 2r long. Where its start falls (the seam) must
    // not split that line in two: the join showed as a dot on the sheet (#19078).
    let (r, h) = (10., 30.);
    for phase in EDGE_ON_PHASES {
        for dir in EDGE_ON_VIEWS {
            let body = cylinder_phased(r, h, phase);
            for (edge, pieces) in drawn_rims(&body, Vec3::new(dir[0], dir[1], dir[2])) {
                let what = format!("phase {phase} view {dir:?} edge {edge}");
                assert_eq!(
                    pieces.len(),
                    1,
                    "{what}: {} drawn pieces, t {:?}",
                    pieces.len(),
                    pieces
                        .iter()
                        .map(|p| (p.t, p.visibility, &p.geometry, p.accuracy))
                        .collect::<Vec<_>>()
                );
                assert_eq!(pieces[0].visibility, Visibility::Visible, "{what}");
                let extent = screen_extent(&pieces[0]);
                assert!(
                    (extent - 2. * r).abs() < 1e-9,
                    "{what}: the line is {extent} mm, not {}",
                    2. * r
                );
            }
        }
    }
}

#[test]
fn an_edge_on_circle_is_drawn_once() {
    // The two halves of a circle seen side-on lie on one line: drawn, they cover it once, so what
    // is drawn adds up to 2r. The back view drew part of it twice (#19078).
    let (r, h) = (10., 30.);
    for phase in EDGE_ON_PHASES {
        for dir in EDGE_ON_VIEWS {
            let body = cylinder_phased(r, h, phase);
            for (edge, pieces) in drawn_rims(&body, Vec3::new(dir[0], dir[1], dir[2])) {
                let drawn: f64 = pieces.iter().map(screen_extent).sum();
                assert!(
                    (drawn - 2. * r).abs() < 1e-9,
                    "phase {phase} view {dir:?} edge {edge}: {drawn} mm drawn of a {} mm line",
                    2. * r
                );
            }
        }
    }
}

#[test]
fn an_edge_on_rim_hidden_in_part_keeps_its_gap() {
    // A cylinder (r 10, z 0 to 30) with a box in front of half its bottom rim, seen along -Y (the
    // eye at +Y; screen x is -X, screen y is Z). The box covers X from -20 to 0 at Z -5 to 5, so
    // on screen the rim is visible from x = -10 to 0 and hidden from 0 to 10: one run each, meeting
    // at x = 0, wherever the circle's seam falls.
    let opts = Options {
        threads: 1,
        ..Options::default()
    };
    let view = View::new(Vec3::new(0., -1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    for phase in EDGE_ON_PHASES {
        let cylinder = prepare(&cylinder_phased(10., 30., phase), &opts).unwrap();
        let front = prepare(&cuboid([-20., 15., -5.], [0., 25., 5.]), &opts).unwrap();
        let d = hidden_lines(
            &[cylinder, front],
            &[identity(0, [0.; 3]), identity(1, [0.; 3])],
            &view,
            &opts,
            &never,
        )
        .unwrap();
        let line = edge_line(&d, 0, 0);
        let drawn: Vec<&Piece> = line.pieces.iter().filter(|p| !p.covered).collect();
        let span = |p: &Piece| {
            let xs: Vec<f64> = p
                .geometry
                .iter()
                .flat_map(|g| [g.point_at(0.).x, g.point_at(1.).x])
                .collect();
            (
                xs.iter().copied().fold(f64::MAX, f64::min),
                xs.iter().copied().fold(f64::MIN, f64::max),
            )
        };
        let runs = |v: Visibility| {
            drawn
                .iter()
                .filter(|p| p.visibility == v)
                .map(|p| span(p))
                .collect::<Vec<_>>()
        };
        let (visible, hidden) = (runs(Visibility::Visible), runs(Visibility::Hidden));
        let what = format!("phase {phase}: visible {visible:?}, hidden {hidden:?}");
        assert_eq!((visible.len(), hidden.len()), (1, 1), "{what}");
        let near = |x: f64, want: f64| (x - want).abs() < 1e-6;
        assert!(near(visible[0].0, -10.) && near(visible[0].1, 0.), "{what}");
        assert!(near(hidden[0].0, 0.) && near(hidden[0].1, 10.), "{what}");
    }
}

/// A piece of an edge-on line from screen x `x0` to `x1` at y = 2, as the geometry step leaves it.
fn flat_piece(t: [f64; 2], visibility: Visibility, covered: bool, x0: f64, x1: f64) -> Piece {
    Piece {
        t,
        visibility,
        covered,
        geometry: vec![Seg2::Line {
            a: Vec2::new(x0, 2.),
            b: Vec2::new(x1, 2.),
        }],
        accuracy: CurveAccuracy::Analytic,
        points: vec![[x0, 2.], [x1, 2.]],
        sag: 0.,
    }
}

/// What `join_edge_on` leaves of `pieces`: each uncovered piece's visibility and screen x range.
fn joined(pieces: Vec<Piece>) -> Vec<(Visibility, f64, f64)> {
    let mut line = Line {
        placement: 0,
        source: Source::Edge {
            edge: 0,
            tangent: false,
        },
        pieces,
    };
    join_edge_on(&mut line, 1e-9);
    let mut out: Vec<(Visibility, f64, f64)> = line
        .pieces
        .iter()
        .filter(|p| !p.covered)
        .map(|p| {
            let (a, b) = (p.geometry[0].point_at(0.).x, p.geometry[0].point_at(1.).x);
            (p.visibility, a.min(b), a.max(b))
        })
        .collect();
    out.sort_by(|x, y| x.1.total_cmp(&y.1));
    out
}

#[test]
fn an_edge_on_lines_visible_run_wins_over_what_lies_under_it() {
    // A point of an edge-on line is the image of two points of the curve, and it is drawn as
    // the more visible of them: a hidden far half under a visible near half is drawn only where
    // nothing more visible lies, and an uncertain stretch only where nothing visible does.
    let v = Visibility::Visible;
    let u = Visibility::Uncertain;
    let h = Visibility::Hidden;
    assert_eq!(
        joined(vec![
            flat_piece([0., 3.], v, false, -5., 5.),
            flat_piece([3., 6.], h, false, 10., -10.)
        ]),
        [(h, -10., -5.), (v, -5., 5.), (h, 5., 10.)],
    );
    assert_eq!(
        joined(vec![
            flat_piece([0., 2.], u, false, -10., 0.),
            flat_piece([2., 4.], v, false, -2., 3.),
            flat_piece([4., 6.], h, false, -10., 10.),
        ]),
        [(u, -10., -2.), (v, -2., 3.), (h, 3., 10.)],
    );
    // A covered piece stays as it is and takes no part.
    assert_eq!(
        joined(vec![
            flat_piece([0., 3.], v, false, -5., 5.),
            flat_piece([3., 6.], v, true, -10., 10.)
        ]),
        [(v, -5., 5.)],
    );
}

/// #31049: the cube [0, 10]³ seen along (−1, −1, −0.5). The back upright edge x = y = 0 falls on
/// screen on the front one, x = y = 10, for its lower half, where its rays leave the cube
/// exactly through that front edge: they run inside the cube first, so the whole back edge is
/// hidden, not undecided where the front edge lies over it. The front and side edges stay
/// visible.
#[test]
fn a_hidden_edge_under_a_visible_edge_is_hidden() {
    let cube = cuboid([0.; 3], [10.; 3]);
    let def = prepare(&cube, &Options::default()).unwrap();
    let view = View::new(Vec3::new(-1., -1., -0.5), Vec3::new(0., 0., 1.)).unwrap();
    let d = hidden_lines(
        &[def],
        &[identity(0, [0.; 3])],
        &view,
        &Options::default(),
        &never,
    )
    .unwrap();
    let mut upright = 0;
    for (e, edge) in cube.shells[0].edges.iter().enumerate() {
        let Curve::Line { start, end } = edge.curve else {
            continue;
        };
        if start[0] != end[0] || start[1] != end[1] {
            continue;
        }
        upright += 1;
        let want = if start[0] == 0. && start[1] == 0. {
            Visibility::Hidden
        } else {
            Visibility::Visible
        };
        let got: Vec<Visibility> = edge_line(&d, 0, e)
            .pieces
            .iter()
            .map(|p| p.visibility)
            .collect();
        assert!(
            !got.is_empty() && got.iter().all(|v| *v == want),
            "upright edge at ({}, {}): {got:?}",
            start[0],
            start[1]
        );
    }
    assert_eq!(upright, 4);
}

/// A wall 10 high on a closed cubic B-spline profile of two Bézier pieces, as one face whose
/// seam is the line up from the profile's first point: the teardrop of #31051, its pieces
/// meeting at a 77° corner at the origin and tangentially at (14, 0). `start_at_corner` starts
/// the profile at the corner (the seam is a crease), otherwise at (14, 0) (the seam is smooth).
fn teardrop_wall(start_at_corner: bool) -> Brep {
    let a = [[0., 0.], [10., -8.], [14., -4.], [14., 0.]];
    let b = [[14., 0.], [14., 4.], [10., 8.], [0., 0.]];
    let profile: Vec<[f64; 2]> = if start_at_corner {
        vec![a[0], a[1], a[2], a[3], b[1], b[2], b[3]]
    } else {
        vec![b[0], b[1], b[2], b[3], a[1], a[2], a[3]]
    };
    let at = |p: [f64; 2], z: f64| [p[0], p[1], z];
    let knots = vec![0., 0., 0., 0., 0.5, 0.5, 0.5, 1., 1., 1., 1.];
    let ring = |z: f64, v: u32| Edge {
        vertices: [v, v],
        curve: Curve::Spline {
            knots: knots.clone(),
            points: profile.iter().map(|p| at(*p, z)).collect(),
        },
    };
    let first = profile[0];
    let seam = Edge {
        vertices: [0, 1],
        curve: Curve::Line {
            start: at(first, 0.),
            end: at(first, 10.),
        },
    };
    let face = Face {
        loops: vec![vec![
            uses(0, true),
            uses(2, true),
            uses(1, false),
            uses(2, false),
        ]],
        surface: Surface::Spline {
            u_knots: knots.clone(),
            v_knots: vec![0., 0., 1., 1.],
            points: profile
                .iter()
                .map(|p| vec![at(*p, 0.), at(*p, 10.)])
                .collect(),
        },
        forward: true,
    };
    Brep {
        shells: vec![Shell {
            vertices: vec![at(first, 0.), at(first, 10.)],
            edges: vec![ring(0., 0), ring(10., 1), seam],
            faces: vec![face],
        }],
    }
}

/// #31051: a face's own seam where its two sides meet at an angle is a crease, and drawn: the
/// teardrop wall's corner line, seen from the front, is visible as it is when the corner lies
/// between two faces. A seam across which the face is smooth is still not drawn.
#[test]
fn a_crease_along_a_faces_own_seam_is_drawn() {
    let view = View::new(Vec3::new(1., 0.4, -0.5), Vec3::new(0., 0., 1.)).unwrap();
    let opts = Options {
        freeform: true,
        ..Options::default()
    };
    for (start_at_corner, drawn) in [(true, true), (false, false)] {
        let def = prepare(&teardrop_wall(start_at_corner), &opts).unwrap();
        assert_eq!(
            def.report.seam_edges,
            usize::from(!drawn),
            "starting at the corner: {start_at_corner}"
        );
        let d = hidden_lines(&[def], &[identity(0, [0.; 3])], &view, &opts, &never).unwrap();
        let seen = d.lines.iter().any(|l| {
            matches!(l.source, Source::Edge { edge: 2, .. })
                && l.pieces
                    .iter()
                    .any(|p| p.visibility == Visibility::Visible && !p.covered)
        });
        assert_eq!(seen, drawn, "starting at the corner: {start_at_corner}");
    }
}

/// A scene where bodies hide, cross and lie on each other's lines: two boxes sharing a face (their
/// edges there coincide, so one covers the other's), a torus over a bar, a cylinder standing in
/// front of the boxes, a sphere behind them, and a box far off to one side.
fn overlapping_scene() -> (Vec<Prepared>, Vec<Placement>) {
    let o = Options::default();
    let defs = vec![
        prepare(&cuboid([0.; 3], [10.; 3]), &o).unwrap(),
        prepare(&cuboid([10., 0., 0.], [20., 10., 10.]), &o).unwrap(),
        prepare(&torus(8., 2.), &o).unwrap(),
        prepare(&cuboid([-20., -1., -12.], [30., 1., -10.]), &o).unwrap(),
        prepare(&cylinder(3., 14.), &o).unwrap(),
        prepare(&sphere(6.), &o).unwrap(),
        prepare(&cuboid([200.; 3], [210.; 3]), &o).unwrap(),
    ];
    let scene = vec![
        identity(0, [0.; 3]),
        identity(1, [0.; 3]),
        identity(2, [5., 5., 0.]),
        identity(3, [0.; 3]),
        identity(4, [10., -6., -2.]),
        identity(5, [10., 16., 5.]),
        identity(6, [0.; 3]),
    ];
    (defs, scene)
}

#[test]
fn lines_drawn_for_some_bodies_are_those_of_the_whole_drawing() {
    let (defs, scene) = overlapping_scene();
    for d in [
        Vec3::new(0., 1., 0.),
        Vec3::new(0., 0., -1.),
        Vec3::new(-1., 1.5, -0.7),
        Vec3::new(1., 0., 0.),
    ] {
        let view = View::new(d, Vec3::new(0., 0., 1.))
            .or_else(|_| View::new(d, Vec3::new(0., 1., 0.)))
            .unwrap();
        let opts = Options::default();
        let whole = hidden_lines(&defs, &scene, &view, &opts, &never).unwrap();
        assert!(
            whole.stats.covered_pieces > 0,
            "{d:?}: no line covers another"
        );
        // Every choice of the bodies whose lines are drawn.
        for mask in 0u32..(1 << scene.len()) {
            let lines_of: Vec<bool> = (0..scene.len()).map(|i| mask & (1 << i) != 0).collect();
            let some = hidden_lines_of_on(&defs, &scene, &lines_of, &view, &opts, &never, &Threads)
                .unwrap();
            // The wanted lines, in order, are the whole drawing's; the others have no pieces,
            // or are left out.
            let drawn = |d: &Drawing| -> Vec<String> {
                d.lines
                    .iter()
                    .filter(|l| lines_of[l.placement])
                    .map(|l| format!("{l:?}"))
                    .collect()
            };
            assert_eq!(drawn(&some), drawn(&whole), "{d:?}, mask {mask:b}");
            for l in some.lines.iter().filter(|l| !lines_of[l.placement]) {
                assert!(l.pieces.is_empty(), "{d:?}, mask {mask:b}: {l:?}");
            }
            // With no line wanted, nothing is crossed or classified. (Otherwise the tests
            // counted need not fall: the grid is sized from the chords there are.)
            if mask == 0 {
                assert_eq!(
                    (some.stats.crossing_tests, some.stats.pieces),
                    (0, 0),
                    "{d:?}"
                );
            }
        }
    }
}

#[test]
fn lines_wanted_must_name_each_placement_or_none() {
    let (defs, scene) = overlapping_scene();
    let view = View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap();
    let opts = Options::default();
    let whole = hidden_lines(&defs, &scene, &view, &opts, &never).unwrap();
    let all = hidden_lines_of_on(&defs, &scene, &[], &view, &opts, &never, &Threads).unwrap();
    assert_eq!(format!("{:?}", all.lines), format!("{:?}", whole.lines));
    assert!(matches!(
        hidden_lines_of_on(&defs, &scene, &[true], &view, &opts, &never, &Threads),
        Err(HlrError::Invalid(_))
    ));
}

/// Two groups of 250 long thin boxes turned 45 degrees, seen along their stacking axis, the
/// unwanted group a millimetre aside: every unwanted chord's screen box covers most of the
/// wanted chords' grid, yet none is near one. Choosing the needed tracks is bounded, so the scene
/// is refused by the crossing budget at once, as main refuses the whole drawing; unbounded, the
/// choice tested about 3e9 pairs first (24 s in a debug build).
#[test]
fn choosing_the_needed_curves_of_crossed_thin_boxes_is_bounded() {
    let o = Options::default();
    let defs = vec![prepare(&cuboid([0.; 3], [100., 0.01, 0.01]), &o).unwrap()];
    let angle = std::f64::consts::FRAC_PI_4;
    let mut scene = Vec::new();
    let mut lines_of = Vec::new();
    for (group, shift) in [(true, 0.), (false, 1.)] {
        for i in 0..250 {
            scene.push(turned_about_z(0, angle, [0., shift, 0.02 * i as f64]));
            lines_of.push(group);
        }
    }
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let whole = hidden_lines(&defs, &scene, &view, &o, &never);
    assert!(
        matches!(whole, Err(HlrError::Budget("crossing pair"))),
        "{:?}",
        whole.err()
    );
    let start = std::time::Instant::now();
    // A safety stop for a regression; the call answers long before it.
    let cancel = || start.elapsed() > std::time::Duration::from_secs(60);
    let got = hidden_lines_of_on(&defs, &scene, &lines_of, &view, &o, &cancel, &Threads);
    let took = start.elapsed();
    assert!(
        matches!(got, Err(HlrError::Budget("crossing pair"))),
        "{:?}",
        got.err()
    );
    assert!(
        took < std::time::Duration::from_secs(5),
        "took {took:?} to refuse"
    );
}

/// Past its work budget, choosing the needed curves gives up and needs them all: the drawing then
/// classifies every unwanted curve too, and its wanted lines are still the whole drawing's.
#[test]
fn needed_curves_past_their_budget_still_draw_the_same_lines() {
    let (defs, scene) = overlapping_scene();
    let opts = Options::default();
    let mut gave_up = 0;
    for d in [Vec3::new(0., 1., 0.), Vec3::new(-1., 1.5, -0.7)] {
        let view = View::new(d, Vec3::new(0., 0., 1.)).unwrap();
        let whole = hidden_lines(&defs, &scene, &view, &opts, &never).unwrap();
        for mask in 0u32..(1 << scene.len()) {
            let lines_of: Vec<bool> = (0..scene.len()).map(|i| mask & (1 << i) != 0).collect();
            let run = |budget| {
                lines_of_within(
                    &defs, &scene, &lines_of, &view, &opts, &never, &Threads, budget,
                )
                .unwrap()
            };
            let (chosen, all) = (run(NEEDED_WORK), run(0));
            let drawn = |d: &Drawing| -> Vec<String> {
                d.lines
                    .iter()
                    .filter(|l| lines_of[l.placement])
                    .map(|l| format!("{l:?}"))
                    .collect()
            };
            assert_eq!(drawn(&all), drawn(&whole), "{d:?}, mask {mask:b}");
            assert_eq!(drawn(&chosen), drawn(&whole), "{d:?}, mask {mask:b}");
            // With no budget, every unwanted curve that is traced is classified.
            assert!(
                all.stats.pieces >= chosen.stats.pieces,
                "{d:?}, mask {mask:b}"
            );
            gave_up += usize::from(all.stats.pieces > chosen.stats.pieces);
        }
    }
    assert!(gave_up > 0, "no choice ran past its budget");
}

/// Two curves seen nearly on each other cross again and again within their sag; when they stay
/// together between every two consecutive crossings only the outermost two cut them, and when
/// they part once, even three thousand crossings along, every crossing does.
#[test]
fn a_long_pair_of_crossings_thins_only_when_the_curves_stay_together() {
    let def = prepare(&cuboid([0.; 3], [1.; 3]), &Options::default()).unwrap();
    let scene = [identity(0, [0.; 3])];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let defs = [def];
    let ctx = context(&defs, &scene, &view, &Options::default(), &never).unwrap();
    let n = 3 * 1024;
    // A zigzag 0.001 either side of a straight run, both sampled at every whole x.
    let zigzag = |apart: Option<usize>| -> C3 {
        C3::Polyline(
            (0..=n)
                .map(|i| {
                    let y = if Some(i) == apart {
                        1.
                    } else if i % 2 == 0 {
                        0.001
                    } else {
                        -0.001
                    };
                    Vec3::new(i as f64, y, 0.)
                })
                .collect(),
        )
    };
    let straight = C3::Polyline((0..=n).map(|i| Vec3::new(i as f64, 0., 0.)).collect());
    let splits_of = |zig: &C3| -> Vec<usize> {
        let mut tracks: Vec<Track> = [zig, &straight]
            .into_iter()
            .map(|curve| Track {
                placement: 0,
                curve,
                range: [0., n as f64],
                source: Source::Edge {
                    edge: 0,
                    tangent: false,
                },
                acc: CurveAccuracy::Analytic,
                own: Vec::new(),
                bound: 0.,
                own_eps: 1e-6,
                own_tol: 0.,
                behind: Vec::new(),
                samples: (0..=n)
                    .map(|k| (k as f64, view.screen(curve.at(k as f64))))
                    .collect(),
                sags: vec![0.01; n],
                splits: Vec::new(),
            })
            .collect();
        crossings_past(&mut tracks, &ctx, CROWDED, false).unwrap();
        tracks.iter().map(|t| t.splits.len()).collect()
    };
    // Together all the way: the outermost two.
    assert_eq!(splits_of(&zigzag(None)), vec![2, 2]);
    // Apart once, two long runs in: every crossing (about one per unit) cuts both.
    let apart = splits_of(&zigzag(Some(2 * 1024 + 7)));
    assert!(apart.iter().all(|&s| s + 10 >= n), "{apart:?}");
}

/// A strip 100 wide and 4 thick wound `turns` times round a 600 column, 2600 high, in `steps`
/// steps whose sides are each two flat triangles: 8 `steps` + 2 plane faces.
fn faceted_strip(steps: usize, turns: f64, start: f64) -> Brep {
    let ring = |k: usize| {
        let t = k as f64 / steps as f64;
        let (sin, cos) = det::sin_cos(start + t * turns * std::f64::consts::TAU);
        [(300., -50.), (300., 50.), (296., 50.), (296., -50.)]
            .map(|(r, w)| [r * cos, r * sin, 50. + 2500. * t + w])
    };
    let vertices: Vec<[f64; 3]> = (0..=steps).flat_map(ring).collect();
    let mut loops: Vec<Vec<usize>> =
        vec![vec![3, 2, 1, 0], (0..4).map(|j| 4 * steps + j).collect()];
    for k in 0..steps {
        for j in 0..4 {
            let (a, b) = (4 * k + j, 4 * k + (j + 1) % 4);
            loops.extend([vec![a, b, b + 4], vec![a, b + 4, a + 4]]);
        }
    }
    let mut edges = Vec::new();
    let mut edge_of = std::collections::BTreeMap::new();
    let faces = loops
        .iter()
        .map(|l| {
            let uses = (0..l.len())
                .map(|i| {
                    let (a, b) = (l[i], l[(i + 1) % l.len()]);
                    let edge = *edge_of.entry((a.min(b), a.max(b))).or_insert_with(|| {
                        edges.push(Edge {
                            vertices: [a as u32, b as u32],
                            curve: Curve::Line {
                                start: vertices[a],
                                end: vertices[b],
                            },
                        });
                        (edges.len() - 1, a)
                    });
                    EdgeUse {
                        edge: edge.0 as u32,
                        forward: edge.1 == a,
                    }
                })
                .collect();
            let [o, u, v] = [l[0], l[1], l[2]].map(|i| vertices[i]);
            Face {
                loops: vec![uses],
                surface: Surface::Plane {
                    origin: o,
                    u_axis: [u[0] - o[0], u[1] - o[1], u[2] - o[2]],
                    v_axis: [v[0] - o[0], v[1] - o[1], v[2] - o[2]],
                },
                forward: true,
            }
        })
        .collect();
    Brep {
        shells: vec![Shell {
            vertices,
            edges,
            faces,
        }],
    }
}

/// A visibility ray meets a few faces of a body however many it has. Two strips wound round a
/// column as a double helix, each side in flat triangles, are drawn with twice and four times
/// the facets: the rays grow with the facets, the faces each is tested against do not (13 to 43
/// here). Before the faces had a grid a ray was tested against every face of a body it reached.
/// Seen from the top, along the strips' sides, many points are left uncertain and are told
/// inside their body or outside it by rays of their own.
#[test]
fn a_visibility_ray_does_not_test_every_face_of_a_faceted_body() {
    let views = [
        View::new(Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)).unwrap(),
        View::new(Vec3::new(1., 1., -1.), Vec3::new(0., 0., 1.)).unwrap(),
        View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap(),
    ];
    for view in &views {
        for steps in [25usize, 50, 100] {
            let defs = [0., std::f64::consts::PI].map(|start| {
                prepare(&faceted_strip(steps, 1.5, start), &Options::default()).unwrap()
            });
            let scene = [identity(0, [0.; 3]), identity(1, [0.; 3])];
            let d = hidden_lines(&defs, &scene, view, &Options::default(), &never).unwrap();
            assert!(d.unsupported.is_empty());
            let faces = 2 * (8 * steps + 2);
            let per_ray = d.stats.face_box_tests as f64 / d.stats.rays as f64;
            assert!(
                per_ray < 50.,
                "{per_ray} of {faces} faces a ray: {:?}",
                d.stats
            );
        }
    }
}

/// A placement is accepted with a rotation up to 1e-9 from one, and the exact tests see a point
/// that much, times its distance from the body's origin, from where the scene does. That is more
/// than the box of a face a thousand times smaller than that distance is grown. The grid over a
/// body's faces is asked where the exact tests look, so a ray at the side of such a face, there
/// also the side of a cell, meets the faces a scan of every face finds. Nothing is gridded before
/// a ray asks.
#[test]
fn the_face_grid_finds_what_testing_every_face_finds_under_a_rotation_at_its_tolerance() {
    // Squares of 0.1 on a board of 2400: one at each corner, and six on the left side of each
    // inner column of the grid's 6 by 6 cells, 4e-7 inside it.
    let size = 0.1;
    let mut corners = Vec::new();
    for x in [-1200., 1200. - size] {
        corners.extend([-1200., 1200. - size].map(|y| [x, y]));
    }
    let sides = [1, 2, 3, 4, 5].map(|k| -1200. + 400. * k as f64 + 4e-7);
    let rows = [-1100., -700., -300., 300., 700., 1100.];
    for x in sides {
        corners.extend(rows.map(|y| [x, y]));
    }
    let shells = corners
        .iter()
        .map(|&[x, y]| {
            let vertices = vec![
                [x, y, 0.],
                [x + size, y, 0.],
                [x + size, y + size, 0.],
                [x, y + size, 0.],
            ];
            let edges = (0..4usize)
                .map(|a| Edge {
                    vertices: [a as u32, ((a + 1) % 4) as u32],
                    curve: Curve::Line {
                        start: vertices[a],
                        end: vertices[(a + 1) % 4],
                    },
                })
                .collect();
            let face = Face {
                loops: vec![(0..4)
                    .map(|edge| EdgeUse {
                        edge,
                        forward: true,
                    })
                    .collect()],
                surface: Surface::Plane {
                    origin: [x, y, 0.],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                },
                forward: true,
            };
            Shell {
                vertices,
                edges,
                faces: vec![face],
            }
        })
        .collect();
    let defs = [prepare(&Brep { shells }, &Options::default()).unwrap()];
    assert_eq!(defs[0].offset, Vec3::ZERO);
    let e = 4.9e-10;
    let turned = Placement {
        body: 0,
        rotation: [
            Vec3::new(1., e, 0.),
            Vec3::new(e, 1., 0.),
            Vec3::new(0., 0., 1.),
        ],
        translation: Vec3::ZERO,
    };
    let scene = [turned];
    let view = View::new(Vec3::new(0., 0., -1.), Vec3::new(0., 1., 0.)).unwrap();
    let opts = Options::default();
    let gridded = context(&defs, &scene, &view, &opts, &never).unwrap();
    let scanned = context(&defs, &scene, &view, &opts, &never).unwrap();
    assert!(gridded.face_grids.iter().all(|g| g.get().is_none()));
    for g in &scanned.face_grids {
        assert!(g.set(FaceGrid { seen: None }).is_ok());
    }
    let (mut met, mut all) = (RayTests::default(), RayTests::default());
    let (mut hidden, mut visible) = (0, 0);
    for x in sides {
        for y in rows {
            for step in -20..=20 {
                let p = Vec3::new(x + 1e-7 * step as f64, y + 0.5 * size, -50.);
                let a =
                    classify_point_counted(&gridded, 0, &[], [gridded.eps_own, 0.], p, &mut met);
                let b =
                    classify_point_counted(&scanned, 0, &[], [scanned.eps_own, 0.], p, &mut all);
                assert_eq!(a, b, "at {p:?}");
                hidden += usize::from(b == Visibility::Hidden);
                visible += usize::from(b == Visibility::Visible);
            }
        }
    }
    assert!(hidden > 100 && visible > 100, "{hidden}, {visible}");
    assert!(met.boxes * 4 < all.boxes, "{} of {}", met.boxes, all.boxes);
}

/// A strip 100 wide and 4 thick wound `turns` times round a 600 column, 2600 high, smooth: each of
/// its four sides one cubic spline face on `n` control points along it, ruled across.
fn smooth_strip(n: usize, turns: f64, start: f64) -> Brep {
    let pt = |k: usize, j: usize| {
        let t = k as f64 / (n - 1) as f64;
        let (sin, cos) = det::sin_cos(start + t * turns * std::f64::consts::TAU);
        let (r, w) = [(300., -50.), (300., 50.), (296., 50.), (296., -50.)][j];
        [r * cos, r * sin, 50. + 2500. * t + w]
    };
    let mut knots = vec![0.; 4];
    knots.extend((1..n - 3).map(|i| i as f64));
    knots.extend([(n - 3) as f64; 4]);
    let vertices: Vec<[f64; 3]> = [0, n - 1]
        .iter()
        .flat_map(|&k| (0..4).map(move |j| pt(k, j)))
        .collect();
    let line = |a: usize, b: usize| Edge {
        vertices: [a as u32, b as u32],
        curve: Curve::Line {
            start: vertices[a],
            end: vertices[b],
        },
    };
    let mut edges: Vec<Edge> = (0..4).map(|j| line(j, (j + 1) % 4)).collect();
    edges.extend((0..4).map(|j| line(4 + j, 4 + (j + 1) % 4)));
    edges.extend((0..4).map(|j| Edge {
        vertices: [j as u32, 4 + j as u32],
        curve: Curve::Spline {
            knots: knots.clone(),
            points: (0..n).map(|k| pt(k, j)).collect(),
        },
    }));
    let u = |edge: usize, forward: bool| EdgeUse {
        edge: edge as u32,
        forward,
    };
    let plane = |a: usize, b: usize, c: usize| {
        let (o, p, q) = (vertices[a], vertices[b], vertices[c]);
        Surface::Plane {
            origin: o,
            u_axis: [p[0] - o[0], p[1] - o[1], p[2] - o[2]],
            v_axis: [q[0] - o[0], q[1] - o[1], q[2] - o[2]],
        }
    };
    let mut faces = vec![
        Face {
            loops: vec![(0..4).rev().map(|j| u(j, false)).collect()],
            surface: plane(3, 2, 1),
            forward: true,
        },
        Face {
            loops: vec![(0..4).map(|j| u(4 + j, true)).collect()],
            surface: plane(4, 5, 6),
            forward: true,
        },
    ];
    for j in 0..4 {
        let m = (j + 1) % 4;
        faces.push(Face {
            loops: vec![vec![
                u(j, true),
                u(8 + m, true),
                u(4 + j, false),
                u(8 + j, false),
            ]],
            surface: Surface::Spline {
                u_knots: vec![0., 0., 1., 1.],
                v_knots: knots.clone(),
                points: [j, m]
                    .iter()
                    .map(|&c| (0..n).map(|k| pt(k, c)).collect())
                    .collect(),
            },
            forward: true,
        });
    }
    Brep {
        shells: vec![Shell {
            vertices,
            edges,
            faces,
        }],
    }
}

/// A ray looks for a crossing of a spline face only in the cells of its sample grid that the face
/// may cross it in, and finds what a search of every cell finds. On a strip wound round a column
/// a ray is left with a few of a side's 4096 cells, more where the side is seen edge-on. Before
/// the cells had bounds every ray looked at all of them, and searched in those near it.
#[test]
fn a_ray_finds_on_a_spline_face_what_a_search_of_every_cell_finds() {
    let mut surfaces: Vec<Surface> = smooth_strip(24, 1.5, 0.3).shells[0].faces[2..]
        .iter()
        .map(|f| f.surface.clone())
        .collect();
    // A rational patch with a crease along it, where its slope jumps inside a cell; and the same
    // patch far from the origin, where a coordinate rounds a hundred thousand times coarser.
    let height = [[0., 9., -4., 2.], [6., -8., 5., 0.], [-3., 7., 8., -6.]];
    surfaces.extend([0., 1e6].map(|x| {
        Surface::RationalSpline {
            u_knots: vec![0., 0., 0.37, 1., 1.],
            v_knots: vec![0., 0., 0., 0.53, 1., 1., 1.],
            homogeneous: (0..3)
                .map(|i| {
                    (0..4)
                        .map(|j| {
                            let w = 1. + 0.8 * ((i + 2 * j) % 3) as f64;
                            [
                                (x + 40. * i as f64) * w,
                                30. * j as f64 * w,
                                height[i][j] * w,
                                w,
                            ]
                        })
                        .collect()
                })
                .collect(),
        }
    }));
    let directions = [
        Vec3::new(0., 1., 0.),
        Vec3::new(1., 1., -1.),
        Vec3::new(0., 0., -1.),
        Vec3::new(0.3, -0.2, 0.9),
        Vec3::new(1., 0.02, 0.01),
    ];
    let (mut found, mut near, mut rays) = (0, 0, 0);
    for surface in &surfaces {
        let domain = surface.bounds();
        let face = body::Face {
            surface: surface.label(),
            nurbs: None,
            domain,
            loops: Vec::new(),
            bound: 0.,
        };
        let S3::Nurbs(n) = S3::of_face(&face).unwrap() else {
            panic!("a spline face");
        };
        let all: Vec<_> = (0..n.g * n.g).map(|k| (k % n.g, k / n.g)).collect();
        for d in directions.map(|d| d.normalized().unwrap()) {
            for k in 0..40 {
                // Through a point of the face, on it, just beside it, and well beside it.
                let at = |x: usize| ((k * x) % 41) as f64 / 40.;
                let [u, v] = [0, 1].map(|c| {
                    let [lo, hi] = domain[c];
                    lo + (hi - lo) * at([17, 23][c])
                });
                let side = d.any_perp() * [0., 1e-9, 1e-3, 5.][k % 4];
                let p = S3::Nurbs(n.clone()).point([u, v]) + side - d * 4000.;
                let (mut hits, mut every) = (Vec::new(), Vec::new());
                S3::Nurbs(n.clone()).ray(p, d, [0., 8000.], &mut hits);
                n.ray_in(&all, p, d, [0., 8000.], &mut every);
                let bits = |h: &[Hit]| -> Vec<_> {
                    h.iter()
                        .map(|h| (h.lam.to_bits(), h.uv.map(f64::to_bits), h.grazing))
                        .collect()
                };
                assert_eq!(bits(&hits), bits(&every), "{d:?} through {u}, {v}");
                let ep = d.any_perp();
                near += n.cells_near(p, [ep, d.cross(ep)], 1e-6).len();
                found += every.len();
                rays += 1;
            }
        }
    }
    assert!(found > rays / 2, "{found} hits of {rays} rays");
    assert!(near < 50 * rays, "{near} cells for {rays} rays");
}

/// A cell whose corners' hull has a side too short to square is kept while the ray is within its
/// reach. The side's length came out 0, and the reach with it, so the cell was dropped.
#[test]
fn a_cell_with_a_side_too_short_to_square_is_kept_within_its_reach() {
    let up = 6.25e-172;
    let cell = [[1.4e-4, 0.], [9.2e-4, 0.], [9.2e-4, up], [1.4e-4, up]];
    let turned = cell.map(|[x, y]| [y, -x]);
    for pts in [cell, turned] {
        assert!(!surface::apart(pts, 1e-3), "{pts:?} is within 1e-3");
        assert!(surface::apart(pts, 1e-4), "{pts:?} is farther than 1e-4");
    }
    // A hull that is one point.
    assert!(!surface::apart([[3., 4.]; 4], 5.1));
    assert!(surface::apart([[3., 4.]; 4], 4.9));
}

#[test]
fn a_face_prepared_alone_has_the_silhouettes_the_whole_body_gives_it() {
    // Faces 0 and 1 are the halves of a sphere, 2 and 3 those of a torus, 4 to 6 a cone's side
    // and caps, 7 a free-form patch.
    let parts = [
        sphere(2.),
        torus(20., 5.),
        turned(1., 2., 3.),
        twisted_patch(),
    ];
    let shells = parts.iter().flat_map(|b| b.shells.clone()).collect();
    let (body, _) = Brep { shells }.body();
    let o = Options {
        freeform: true,
        ..Options::default()
    };
    let views = [
        View::new(Vec3::new(1., 0.3, -0.05), Vec3::new(0., 0., 1.)).unwrap(),
        View::new(Vec3::new(0.3, -0.5, -1.), Vec3::new(0., 1., 0.)).unwrap(),
    ];
    // As text: a float's Debug text is exact.
    let traced = |def: &Prepared, face: usize| -> Vec<String> {
        views
            .iter()
            .flat_map(|v| silhouettes(def, &identity(0, [0.; 3]), v, &o).unwrap())
            .filter(|s| s.face == face)
            .map(|s| format!("{s:?}"))
            .collect()
    };
    let whole = super::prepare(&body, &o).unwrap();
    assert_eq!(whole.faces.len(), 8);
    assert!(whole.report.unsupported_trims.is_empty());
    for face in [0, 2, 4, 7] {
        assert!(!traced(&whole, face).is_empty(), "face {face} has none");
    }
    let mut prior: Option<Prepared> = None;
    let mut asked = [false; 8];
    for face in 0..8 {
        let on_its_surface = |f: usize| f == face || (f < 4 && f / 2 == face / 2);
        let alone = prepare_face(&body, face, None, &o).unwrap();
        let next = prepare_face(&body, face, prior.as_ref(), &o).unwrap();
        // A boundary sampled before is shared.
        for (f, (now, then)) in next
            .faces
            .iter()
            .zip(prior.iter().flat_map(|p| &p.faces))
            .enumerate()
        {
            assert!(!asked[f] || Arc::ptr_eq(&now.trim, &then.trim), "{f}");
        }
        for (f, a) in asked.iter_mut().enumerate() {
            *a |= on_its_surface(f);
            assert_eq!(alone.prepared_face(f), on_its_surface(f), "{f} for {face}");
            assert_eq!(next.prepared_face(f), *a, "{f} after {face}");
        }
        for def in [&alone, &next] {
            assert_eq!(traced(def, face), traced(&whole, face), "face {face}");
            assert!(def.report.unsupported_trims.is_empty());
            assert_eq!(
                def.report.max_trim_chord.to_bits(),
                whole.report.max_trim_chord.to_bits()
            );
            assert_eq!((def.lo, def.hi), (whole.lo, whole.hi));
            for (f, w) in def.faces.iter().zip(&whole.faces) {
                assert_eq!((f.lo, f.hi), (w.lo, w.hi));
                assert_eq!((f.trim.lo, f.trim.hi), (w.trim.lo, w.trim.hi));
                assert_eq!(f.trim.chord_error.to_bits(), w.trim.chord_error.to_bits());
            }
        }
        prior = Some(next);
    }
    assert!(matches!(
        prepare_face(&body, 8, None, &o),
        Err(HlrError::Invalid("face"))
    ));
}

#[test]
fn a_faces_silhouettes_are_traced_without_the_other_faces() {
    // Faces 0 and 1 are the halves of a sphere, 2 and 3 those of a torus, 4 to 6 a cone's side
    // and caps, 7 a free-form patch.
    let parts = [
        sphere(2.),
        torus(20., 5.),
        turned(1., 2., 3.),
        twisted_patch(),
    ];
    let shells = parts.iter().flat_map(|b| b.shells.clone()).collect();
    let (body, _) = Brep { shells }.body();
    let o = Options {
        freeform: true,
        ..Options::default()
    };
    let def = super::prepare(&body, &o).unwrap();
    let (there, view) = (
        identity(0, [0.; 3]),
        View::new(Vec3::new(1., 0.3, -0.05), Vec3::new(0., 0., 1.)).unwrap(),
    );
    let all = silhouettes(&def, &there, &view, &o).unwrap();
    let mut most = 0;
    for face in 0..8 {
        // The two halves share the silhouettes, which name the first of them.
        let named = if face < 4 { face / 2 * 2 } else { face };
        let its: Vec<_> = all.iter().filter(|s| s.face == named).collect();
        let o = Options {
            max_tracks: its.len(),
            ..o
        };
        let alone = face_silhouettes_on(&def, face, &there, &view, &o, &Serial).unwrap();
        // As text: a float's Debug text is exact.
        assert_eq!(format!("{alone:?}"), format!("{its:?}"), "face {face}");
        if !its.is_empty() {
            assert!(matches!(
                silhouettes(&def, &there, &view, &o),
                Err(HlrError::Budget("curve"))
            ));
        }
        most = most.max(its.len());
    }
    assert!(most > 0 && most < all.len());
    assert!(face_silhouettes_on(&def, 8, &there, &view, &o, &Serial)
        .unwrap()
        .is_empty());
}

#[test]
fn a_face_is_not_prepared_with_what_was_prepared_of_another_body() {
    let body_of = |parts: &[Brep]| {
        let shells = parts.iter().flat_map(|b| b.shells.clone()).collect();
        Brep { shells }.body().0
    };
    let o = Options::default();
    let body = body_of(&[torus(20., 3.), torus(20., 5.)]);
    let whole = super::prepare(&body, &o).unwrap();
    // The same faces elsewhere, and other faces around the same place.
    let there = super::prepare(&body.moved([1., 0., 0.]).unwrap(), &o).unwrap();
    let ring = super::prepare(&body_of(&[torus(20., 5.)]), &o).unwrap();
    assert!(there.faces.len() == whole.faces.len() && there.offset != whole.offset);
    assert!(ring.faces.len() != whole.faces.len() && ring.offset == whole.offset);
    for other in [&there, &ring] {
        let alone = prepare_face(&body, 0, Some(other), &o).unwrap();
        for (f, face) in alone.faces.iter().enumerate() {
            assert_eq!(alone.prepared_face(f), f < 2, "{f}");
            assert!(other
                .faces
                .iter()
                .all(|p| !Arc::ptr_eq(&face.trim, &p.trim)));
            let t = &whole.faces[f].trim;
            assert_eq!((face.trim.lo, face.trim.hi), (t.lo, t.hi), "{f}");
        }
    }
}

/// The chart of a whole tube starts and ends at one point, its outer equator. A point just short of
/// the end is as near the first sample as the last one: its parameters are found all the same,
/// from nothing and from either end.
#[test]
fn a_point_beside_the_start_of_a_whole_tube_has_its_own_parameters() {
    let tau = std::f64::consts::TAU;
    let torus = Analytic::Torus {
        c: Vec3::new(0., 0., 41.327),
        a: Vec3::new(0., 0., 1.),
        major: 7.313,
        minor: 1.711,
    };
    let s = S3::from_analytic(&torus, [0., tau], Vec3::ZERO).unwrap();
    for angle in [1e-9, 1e-6, 1e-3, 0.01, 0.03, 0.083, 0.2] {
        for v in [angle, tau - angle] {
            let p = s.point([1.37, v]);
            for hint in [None, Some([1.37, 0.]), Some([1.37, tau])] {
                let uv = s.inverse(p, hint).unwrap();
                let off = s.point(uv).dist(p);
                assert!(off < 1e-12, "{v} from {hint:?}: {uv:?}, {off} away");
            }
        }
    }
}

/// A closed profile can have a corner where it starts and ends. A point off the ring beyond that
/// corner is nearest to the corner itself, from nothing and from either end.
#[test]
fn a_point_beyond_the_corner_a_closed_profile_starts_at_is_nearest_to_it() {
    let at = |r: f64, h: f64| Vec3::new(r, 0., h);
    let corner = at(8.4537, 0.);
    let profile = vec![corner, at(11.2791, -2.0841), at(11.6143, 2.9179), corner];
    let (origin, up) = (Vec3::ZERO, Vec3::new(0., 0., 1.));
    let turn = [0., std::f64::consts::TAU];
    let ring = surface::Rev::new(origin, up, None, C3::Polyline(profile), turn).unwrap();
    let s = S3::Rev(Box::new(ring));
    let [first, last] = s.domain()[1];
    for off in [1e-6, 1e-4, 1e-2, 0.26] {
        for lean in [-0.37, 0., 0.37] {
            let p = corner + at(-off, lean * off);
            for hint in [None, Some([0., first]), Some([0., last])] {
                let uv = s.inverse(p, hint).unwrap();
                let miss = s.point(uv).dist(corner);
                assert!(
                    miss < 1e-12,
                    "{off} {lean} from {hint:?}: {uv:?}, {miss} away"
                );
            }
        }
    }
}

/// The sheet a polynomial of degree 3 or less each way gives over `u` and `v`, as a face alone.
fn cubic_sheet(at: impl Fn(f64, f64) -> [f64; 3], u: [f64; 2], v: [f64; 2]) -> Brep {
    // The control points of the cubic through its values at 0, 1/3, 2/3 and 1.
    let control = |[a, b, c, d]: [[f64; 3]; 4]| -> Vec<[f64; 3]> {
        let mix = |w: [f64; 4]| {
            std::array::from_fn(|k| w[0] * a[k] + w[1] * b[k] + w[2] * c[k] + w[3] * d[k])
        };
        let (near, far) = ([-5. / 6., 3., -1.5, 1. / 3.], [1. / 3., -1.5, 3., -5. / 6.]);
        vec![a, mix(near), mix(far), d]
    };
    let third = |[lo, hi]: [f64; 2], i: usize| lo + (hi - lo) * i as f64 / 3.;
    let rows: Vec<Vec<[f64; 3]>> = (0..4)
        .map(|i| control(std::array::from_fn(|j| at(third(u, i), third(v, j)))))
        .collect();
    let columns: Vec<Vec<[f64; 3]>> = (0..4)
        .map(|j| control(std::array::from_fn(|i| rows[i][j])))
        .collect();
    let points: Vec<Vec<[f64; 3]>> = (0..4)
        .map(|i| (0..4).map(|j| columns[j][i]).collect())
        .collect();
    let knots = || [[0.; 4], [1.; 4]].concat();
    let row = |i: usize| points[i].clone();
    let column = |j: usize| points.iter().map(|r| r[j]).collect::<Vec<_>>();
    let edge = |vertices, points| Edge {
        vertices,
        curve: Curve::Spline {
            knots: knots(),
            points,
        },
    };
    Brep {
        shells: vec![Shell {
            vertices: vec![points[0][0], points[3][0], points[3][3], points[0][3]],
            edges: vec![
                edge([0, 1], column(0)),
                edge([1, 2], row(3)),
                edge([3, 2], column(3)),
                edge([0, 3], row(0)),
            ],
            faces: vec![Face {
                loops: vec![vec![
                    uses(0, true),
                    uses(1, true),
                    uses(2, false),
                    uses(3, false),
                ]],
                surface: Surface::Spline {
                    u_knots: knots(),
                    v_knots: knots(),
                    points,
                },
                forward: true,
            }],
        }],
    }
}

/// The outlines traced on `sheet` seen up along z, each with the parts behind its cusps found for
/// a margin of `own_eps`.
fn traced_from_below(sheet: &Brep, own_eps: f64) -> Vec<(silhouette::Sil, Vec<[f64; 2]>)> {
    let options = Options {
        freeform: true,
        ..Options::default()
    };
    let def = prepare(sheet, &options).unwrap();
    let face = &def.faces[0];
    let mut outlines = Vec::new();
    let up = Vec3::new(0., 0., 1.);
    let parts = [(&face.surface, &*face.trim)];
    silhouette::silhouettes(&parts, face.analytic, up, &mut outlines, &|| false);
    let behind = |s: silhouette::Sil| {
        let parts = behind_cusps(&s, &[face], up, own_eps);
        (s, parts)
    };
    outlines.into_iter().map(behind).collect()
}

/// The sheet (u, v^3 + u v, v) seen up along z has its outline at u = -3 v^2, with a cusp at v = 0,
/// and the sight line through the outline's point at v meets the sheet again at -2 v. Where the
/// sheet ends at v = -e, only the outline up to v = e / 2 is behind it, however wide the margin.
#[test]
fn an_outline_past_its_cusp_is_behind_its_sheet_only_as_far_as_that_reaches() {
    for end in [0.013, 0.027, 0.057, 0.171] {
        let sheet = cubic_sheet(
            |u, v| [u, v * v * v + u * v, v],
            [-0.47, 0.53],
            [-end, 0.37],
        );
        let traced = traced_from_below(&sheet, 0.7);
        let [(outline, behind)] = traced.as_slice() else {
            panic!("{} outlines", traced.len());
        };
        let ([cusp], [part]) = (outline.cusps.as_slice(), behind.as_slice()) else {
            panic!("{end}: cusps {:?}, behind {behind:?}", outline.cusps);
        };
        // The sheet's height is v, and across the view y is 0 in the cusp only.
        let from = outline.curve.at(*cusp);
        let v = |t: f64| outline.curve.at(t).z - from.z;
        let at = |t: f64| outline.curve.at(t) - from;
        let end_of = |t: f64| (at(t).y + 2. * det::powi(v(t), 3)).abs();
        let [first, last] = outline.curve.domain();
        assert!(
            end_of(first).max(end_of(last)) < 1e-6,
            "{end}: not in the cusp"
        );
        let furthest = v(part[0]).max(v(part[1]));
        assert!(v(part[0]).min(v(part[1])) > -1e-6, "{end}: {part:?}");
        assert!(
            furthest <= 0.5 * end && furthest > 0.5 * end - 5e-3,
            "{end}: behind up to {furthest}"
        );
    }
}

/// The sheet (u^2 + v^2, w u, u + v) seen up along z has its outline at v = 0, a parabola that turns
/// back sharply on screen, but smoothly. Each sight line through it meets the sheet there alone.
#[test]
fn an_outline_that_turns_back_smoothly_has_no_cusp() {
    for w in [1e-3, 3e-3, 1e-2, 0.1] {
        let sheet = cubic_sheet(
            |u, v| [u * u + v * v, w * u, u + v],
            [-0.97, 0.041],
            [-1.03, 0.91],
        );
        let traced = traced_from_below(&sheet, 0.01);
        assert_eq!(traced.len(), 1, "{w}");
        for (outline, behind) in traced {
            assert!(outline.cusps.is_empty(), "{w}: {:?}", outline.cusps);
            assert!(behind.is_empty(), "{w}: {behind:?}");
        }
    }
}
