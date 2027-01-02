//! Bodies scx makes for the router, read by solidcore through the neutral model: here, since only
//! the composition root sees scx and solidcore together.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;
use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_kernel::api::asked::{self, Fallback};
use solidcraft_kernel::api::record::brep::{Brep, Surface};
use solidcraft_kernel::api::{BackendError, BackendId, HeldBody, HeldKernel, Primitive};
use solidcraft_kernel::held_kernel::WorkKernel;
use solidcraft_kernel::{Body, BoolOp, KernelError, boolean, box_solid, cylinder, measure_mass, sphere, torus, wedge};
use solidcraft_kernel_scx::{NAME, ScxKernel, samples};

/// The product's linear tolerance, mm.
const LINEAR: f64 = 1e-6;
/// How far a coordinate of these bodies, tens of millimetres across, may be out by rounding.
const ROUNDING: f64 = 1e-12;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

type Build = fn() -> solidcraft_kernel::Result<Body>;

struct Case {
    what: &'static str,
    build: Build,
    volume: f64,
    area: f64,
    faces: usize,
    edges: usize,
    /// Checks the record's own numbers against what was asked for.
    holds: fn(&Brep),
}

/// The surface of the one face of `r` that `pick` takes.
fn one<T>(r: &Brep, pick: impl Fn(&Surface) -> Option<T>) -> T {
    let mut found: Vec<T> = r.faces.iter().filter_map(|f| pick(&f.surface)).collect();
    assert_eq!(found.len(), 1, "{:?}", r.faces);
    found.pop().unwrap()
}

fn near(what: &str, got: [f64; 3], want: [f64; 3]) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= ROUNDING), "{what}: {got:?}, not {want:?}");
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn cases() -> [Case; 5] {
    [
        Case {
            what: "a box 10 by 20 by 30",
            build: || box_solid(v(11.0, 2.0, 33.0), v(1.0, 22.0, 3.0)),
            volume: 6000.0,
            area: 2200.0,
            faces: 6,
            edges: 12,
            holds: |r| {
                assert_eq!(r.vertices.len(), 8);
                for x in [1.0, 11.0] {
                    for y in [2.0, 22.0] {
                        for z in [3.0, 33.0] {
                            let at = |p: [f64; 3]| p.iter().zip([x, y, z]).all(|(a, b)| (a - b).abs() <= ROUNDING);
                            assert_eq!(r.vertices.iter().filter(|w| at(w.point)).count(), 1, "the corner ({x}, {y}, {z})");
                        }
                    }
                }
            },
        },
        Case {
            what: "a cylinder of radius 4, 5 high",
            build: || cylinder(v(1.0, 2.0, 3.0), v(0.0, 0.0, 2.0), 4.0, 5.0),
            volume: 80.0 * PI,
            area: 72.0 * PI,
            faces: 3,
            edges: 3,
            holds: |r| {
                let (frame, radius) = one(r, |s| if let Surface::Cylinder { frame, radius } = s { Some((frame.clone(), *radius)) } else { None });
                assert_eq!(radius, 4.0);
                assert_eq!([frame.origin[0], frame.origin[1]], [1.0, 2.0]);
                near("its axis", cross(frame.x_axis, frame.y_axis), [0.0, 0.0, 1.0]);
                let mut heights: Vec<f64> = r.vertices.iter().map(|w| w.point[2]).collect();
                heights.sort_by(f64::total_cmp);
                assert_eq!(heights, [3.0, 8.0]);
            },
        },
        Case {
            what: "a cylinder of radius 1.5 leaning along (1, 1, 1), 4 long, built backwards",
            build: || cylinder(v(1.0, -2.0, 0.5), v(1.0, 1.0, 1.0), 1.5, -4.0),
            volume: 9.0 * PI,
            area: 16.5 * PI,
            faces: 3,
            edges: 3,
            holds: |r| {
                let (frame, radius) = one(r, |s| if let Surface::Cylinder { frame, radius } = s { Some((frame.clone(), *radius)) } else { None });
                assert_eq!(radius, 1.5);
                let along = 1.0 / 3.0_f64.sqrt();
                near("its axis", cross(frame.x_axis, frame.y_axis), [along; 3]);
            },
        },
        Case {
            what: "a sphere of radius 4",
            build: || sphere(v(1.0, 2.0, 3.0), 4.0),
            volume: 256.0 / 3.0 * PI,
            area: 64.0 * PI,
            faces: 1,
            edges: 1,
            holds: |r| {
                let (frame, radius) = one(r, |s| if let Surface::Sphere { frame, radius } = s { Some((frame.clone(), *radius)) } else { None });
                assert_eq!((frame.origin, radius), ([1.0, 2.0, 3.0], 4.0));
            },
        },
        Case {
            what: "a torus of radii 5 and 2",
            build: || torus(v(1.0, 2.0, 3.0), 5.0, 2.0),
            volume: 40.0 * PI * PI,
            area: 40.0 * PI * PI,
            faces: 1,
            edges: 2,
            holds: |r| {
                let (frame, major, minor) = one(r, |s| match s {
                    Surface::Torus { frame, major_radius, minor_radius, .. } => Some((frame.clone(), *major_radius, *minor_radius)),
                    _ => None,
                });
                assert_eq!((frame.origin, major, minor), ([1.0, 2.0, 3.0], 5.0, 2.0));
                near("its axis", cross(frame.x_axis, frame.y_axis), [0.0, 0.0, 1.0]);
            },
        },
    ]
}

/// `build` run with scx alone: what it does not make is refused, never solidcore's.
fn by_scx<T>(build: impl FnOnce() -> T) -> T {
    WorkKernel::only(Arc::new(ScxKernel)).run(build)
}

/// Each face of `b` by the middle of its area, to a thousandth, with the names it carries by history
/// and by construction, in order: the two kernels number their faces each in its own.
fn names(b: &Body) -> Vec<([i64; 3], String)> {
    let history = b.history().unwrap();
    let sources = b.face_sources().unwrap_or_default();
    let mut all: Vec<([i64; 3], String)> = (0..b.face_count())
        .map(|face| {
            let (_, middle) = b.face_centroid(face).unwrap().unwrap();
            let at = [middle.x, middle.y, middle.z].map(|c| (c * 1e3).round() as i64);
            (at, format!("{:?}, {:?}", history.faces[face], sources.get(face)))
        })
        .collect();
    all.sort();
    all
}

/// The vertices of `b`, in the order of their coordinates to a thousandth.
fn vertices(b: &Body) -> Vec<[f64; 3]> {
    let mut all: Vec<[f64; 3]> = b.record().vertices.iter().map(|w| w.point).collect();
    all.sort_by_key(|p| p.map(|c| (c * 1e3).round() as i64));
    all
}

/// Each primitive is held by scx, and solidcore reads it: the record's own numbers are those asked
/// for, and solidcore's measure of it is the volume and area worked out by hand.
#[test]
fn solidcore_reads_the_primitives_scx_makes() {
    for case in cases() {
        let what = case.what;
        let body = by_scx(case.build).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(body.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
        body.require_brep(what).unwrap();
        assert_eq!((body.face_count(), body.edge_count()), (case.faces, case.edges), "{what}");
        let record = body.record();
        assert_eq!((record.faces.len(), record.edges.len()), (case.faces, case.edges), "{what}: in the record");
        (case.holds)(record);
        assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
        let mass = measure_mass(&body).unwrap();
        assert!((mass.volume - case.volume).abs() <= LINEAR * case.area, "{what}: volume {} for {}", mass.volume, case.volume);
        assert!((mass.area - case.area).abs() <= LINEAR * case.area, "{what}: area {} for {}", mass.area, case.area);
    }
}

type Made = Result<Arc<dyn HeldBody>, BackendError>;

/// scx giving this body for whatever primitive it is asked for.
#[derive(Debug)]
struct Sample(fn() -> Made);

impl HeldKernel for Sample {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn primitive(&self, _: &Primitive) -> Option<Made> {
        Some((self.0)())
    }
}

/// Walls that are spline surfaces in the neutral model, most of them nets of something else, are read
/// by solidcore as such, and its measure of the body is the volume worked out by hand: a coil's is its
/// section's area times the way the middle of it goes round the axis, that of a wire along a helix its
/// section's times the helix's length, a twisted bar's that of the straight one, and a narrowing one's
/// that of a pyramid cut off.
#[test]
fn solidcore_reads_walls_scx_gives_as_nets() {
    // Three turns, each the slanted side over 20 pi round and 5 up.
    let helix = 3.0 * (400.0 * PI * PI + 25.0).sqrt();
    let samples: [(_, fn() -> Made, _, _); 5] = [
        ("a coil", samples::coil, 0.5 * 5.5 * 4.0 * PI, 4),
        ("a spring", samples::spring, 60.0 * PI * PI, 1),
        ("a wire along a helix", samples::wire_along_a_helix, PI * helix, 1),
        ("a twisted bar", samples::twisted_bar, 5000.0, 4),
        ("a narrowing bar", samples::narrowing_bar, 8750.0 / 3.0, 4),
    ];
    for (what, make, volume, walls) in samples {
        let body = WorkKernel::only(Arc::new(Sample(make))).run(|| box_solid(Vec3::ZERO, v(1.0, 1.0, 1.0))).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(body.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
        body.require_brep(what).unwrap();
        let nets = body.record().faces.iter().filter(|f| !matches!(f.surface, Surface::Plane { .. })).count();
        assert_eq!((nets, body.face_count()), (walls, walls + 2), "{what}");
        assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
        let mass = measure_mass(&body).unwrap();
        assert!((mass.volume - volume).abs() <= LINEAR * mass.area, "{what}: volume {} for {volume}", mass.volume);
    }
}

/// The same primitive made by solidcore has the same names on its faces and its vertices, the ends
/// of its seams, in the same places: a pick or a name saved on one finds the same thing on the other.
#[test]
fn faces_are_named_and_seams_placed_as_solidcore_has_them() {
    for case in cases() {
        let what = case.what;
        let (theirs, own) = (by_scx(case.build).unwrap(), WorkKernel::solidcore().run(case.build).unwrap());
        assert!(own.held_body().is_none(), "{what}");
        assert_eq!(names(&theirs), names(&own), "{what}");
        let (theirs, own) = (vertices(&theirs), vertices(&own));
        assert_eq!(theirs.len(), own.len(), "{what}");
        for (t, o) in theirs.into_iter().zip(own) {
            assert!(t.iter().zip(o).all(|(t, o)| (t - o).abs() <= LINEAR), "{what}: {t:?} for solidcore's {o:?}");
        }
    }
}

#[test]
fn what_scx_does_not_make_is_refused_by_its_name() {
    let refused = by_scx(|| wedge(Vec3::ZERO, v(4.0, 4.0, 4.0), [1.0, 3.0], [1.0, 3.0])).unwrap_err();
    assert!(matches!(&refused, KernelError::Refused { kernel, .. } if kernel == NAME), "{refused:?}");
}

struct Pair {
    what: &'static str,
    a: Build,
    b: Build,
    op: BoolOp,
    volume: f64,
    area: f64,
    faces: usize,
    edges: usize,
}

fn pairs() -> [Pair; 8] {
    let cube = || box_solid(Vec3::ZERO, v(10.0, 10.0, 10.0));
    let ledge = || box_solid(v(2.0, -2.0, 10.0), v(5.0, 5.0, 12.0));
    [
        Pair {
            what: "a hole of radius 2 through a box 10 by 20 by 30",
            a: || box_solid(Vec3::ZERO, v(10.0, 20.0, 30.0)),
            b: || cylinder(v(5.0, 10.0, -5.0), Vec3::Z, 2.0, 40.0),
            op: BoolOp::Cut,
            volume: 6000.0 - 120.0 * PI,
            area: 2200.0 + 112.0 * PI,
            faces: 7,
            edges: 15,
        },
        Pair {
            what: "two cubes that overlap in a corner 5 wide",
            a: cube,
            b: || box_solid(v(5.0, 5.0, 5.0), v(15.0, 15.0, 15.0)),
            op: BoolOp::Union,
            volume: 1875.0,
            area: 1050.0,
            faces: 12,
            edges: 30,
        },
        Pair {
            what: "the upper half of a ball of radius 4",
            a: || sphere(Vec3::ZERO, 4.0),
            b: || box_solid(v(-10.0, -10.0, 0.0), v(10.0, 10.0, 10.0)),
            op: BoolOp::Intersect,
            volume: 128.0 * PI / 3.0,
            area: 48.0 * PI,
            faces: 2,
            edges: 2,
        },
        Pair {
            what: "two cubes side by side",
            a: cube,
            b: || box_solid(v(10.0, 0.0, 0.0), v(20.0, 10.0, 10.0)),
            op: BoolOp::Union,
            volume: 2000.0,
            area: 1000.0,
            faces: 6,
            edges: 12,
        },
        Pair {
            what: "a slot 10 wide and 5 deep across a bar 30 by 10 by 10",
            a: || box_solid(Vec3::ZERO, v(30.0, 10.0, 10.0)),
            b: || box_solid(v(10.0, -1.0, 5.0), v(20.0, 11.0, 11.0)),
            op: BoolOp::Cut,
            volume: 2500.0,
            area: 1400.0,
            faces: 10,
            edges: 24,
        },
        Pair {
            what: "a box on a cube, hanging over its front",
            a: cube,
            b: ledge,
            op: BoolOp::Union,
            volume: 1042.0,
            area: 652.0,
            faces: 12,
            edges: 28,
        },
        Pair { what: "the same, the box first", a: ledge, b: cube, op: BoolOp::Union, volume: 1042.0, area: 652.0, faces: 12, edges: 28 },
        Pair {
            what: "a wall across a bar, with a shelf level with the bar's top on one side of it",
            a: || box_solid(Vec3::ZERO, v(30.0, 10.0, 10.0)),
            b: || {
                let (shelf, wall) = (box_solid(v(0.0, 10.0, 0.0), v(10.0, 20.0, 10.0))?, box_solid(v(10.0, -5.0, 0.0), v(20.0, 20.0, 15.0))?);
                Ok(boolean(&shelf, &wall, BoolOp::Union)?.unwrap())
            },
            op: BoolOp::Union,
            volume: 6750.0,
            area: 2550.0,
            faces: 13,
            edges: 33,
        },
    ]
}

fn measured(what: &str, body: &Body, pair: &Pair) {
    assert_eq!(body.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
    assert_eq!((body.face_count(), body.edge_count()), (pair.faces, pair.edges), "{what}");
    assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
    let mass = measure_mass(body).unwrap();
    assert!((mass.volume - pair.volume).abs() <= LINEAR * pair.area, "{what}: volume {} for {}", mass.volume, pair.volume);
    assert!((mass.area - pair.area).abs() <= LINEAR * pair.area, "{what}: area {} for {}", mass.area, pair.area);
}

/// Booleans of scx's own bodies, measured by solidcore against the volume and area worked out by
/// hand.
#[test]
fn solidcore_reads_the_booleans_scx_makes() {
    for pair in pairs() {
        let what = pair.what;
        let made = by_scx(|| boolean(&(pair.a)()?, &(pair.b)()?, pair.op)).unwrap_or_else(|e| panic!("{what}: {e}")).unwrap();
        measured(what, &made, &pair);
    }
}

/// Each edge of `b` by its two ends, to a thousandth, with what it came from, in order.
fn edges_came_from(b: &Body) -> Vec<([[i64; 3]; 2], String)> {
    let record = b.record();
    let end = |vertex: u32| record.vertices[vertex as usize].point.map(|c| (c * 1e3).round() as i64);
    let history = b.history().unwrap();
    assert_eq!(history.edges.len(), record.edges.len());
    let mut all: Vec<_> = record
        .edges
        .iter()
        .zip(&history.edges)
        .map(|(edge, prov)| {
            let mut ends = edge.vertices.map(end);
            ends.sort_unstable();
            (ends, format!("{:?}", prov.origins))
        })
        .collect();
    all.sort();
    all
}

/// solidcore's own two bodies, taken over by scx through the neutral model for the boolean: the
/// result measures the same, and each face and edge is traced to the same faces and edges of the two
/// as in solidcore's boolean of them.
#[test]
fn a_boolean_on_scx_traces_solidcores_bodies_as_solidcore_does() {
    for pair in pairs() {
        let what = pair.what;
        let (a, b) = WorkKernel::solidcore().run(|| ((pair.a)().unwrap(), (pair.b)().unwrap()));
        let own = WorkKernel::solidcore().run(|| boolean(&a, &b, pair.op)).unwrap().unwrap();
        let made = asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), || boolean(&a, &b, pair.op)));
        let made = made.unwrap_or_else(|e| panic!("{what}: {e}")).unwrap();
        measured(what, &made, &pair);
        assert_eq!(names(&made), names(&own), "{what}");
        let (mut made_edges, mut own_edges) = (edges_came_from(&made), edges_came_from(&own));
        // solidcore cuts a closed edge at the seam of a round face beside it (the half ball's rim is
        // two edges, each from the same two faces): of such an edge it is compared what it came from,
        // not where it ends nor how often it is there. How many edges scx makes, `measured` has
        // compared with the count by hand.
        if own.edge_count() != pair.edges {
            let cut: Vec<String> =
                own_edges.iter().filter(|(_, from)| own_edges.iter().filter(|e| e.1 == *from).count() > 1).map(|e| e.1.clone()).collect();
            assert!(!cut.is_empty(), "{what}");
            for edges in [&mut made_edges, &mut own_edges] {
                edges.iter_mut().filter(|(_, from)| cut.contains(from)).for_each(|(ends, _)| *ends = [[0; 3]; 2]);
                edges.sort();
                edges.dedup();
            }
        }
        assert_eq!(made_edges, own_edges, "{what}");
    }
}

/// What scx says of a join comes through the router to the work that asked for it, where a feature
/// takes it as its warning: two cubes that share one corner, and nothing of two that overlap.
#[test]
fn what_scx_says_of_a_join_reaches_the_feature() {
    let joined = |from: f64| {
        let (made, notes) = asked::noting(|| {
            by_scx(|| boolean(&box_solid(Vec3::ZERO, v(10.0, 10.0, 10.0))?, &box_solid(v(from, from, from), v(20.0, 20.0, 20.0))?, BoolOp::Union))
        });
        made.unwrap().unwrap();
        notes.into_iter().map(|note| note.text).collect::<Vec<_>>()
    };
    let said = joined(10.0);
    assert!(matches!(said.as_slice(), [one] if one.contains("may come apart")), "{said:?}");
    assert_eq!(joined(5.0), Vec::<String>::new());
}
