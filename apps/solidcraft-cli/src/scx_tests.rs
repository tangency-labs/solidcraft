//! Bodies scx makes for the router, read by solidcore through the neutral model: here, since only
//! the composition root sees scx and solidcore together.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

use cad_geom::det::DetMath as _;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::api::asked::{self, Fallback};
use solidcraft_kernel::api::neutral::SurfaceCarrier;
use solidcraft_kernel::api::record::brep::{Brep, Surface};
use solidcraft_kernel::api::{BackendError, BackendId, HandedOver, HeldBody, HeldKernel, Item, NeutralBody, NotKeptReason, Primitive};
use solidcraft_kernel::held_kernel::WorkKernel;
use solidcraft_kernel::{
    Body, BoolOp, KernelError, SplitTool, boolean, box_solid, chamfer, cylinder, draft, extrude_sheet, fillet, measure_mass, revolve, sphere,
    split_body, torus, wedge,
};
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

/// Walls the neutral model holds only as nets are read by solidcore as such, and its measure of the
/// body is the volume worked out by hand: a coil's is its section's area times the way the middle of
/// it goes round the axis, a twisted bar's that of the straight one, a narrowing one's that of a
/// pyramid cut off.
#[test]
fn solidcore_reads_walls_scx_gives_as_nets() {
    let samples: [(_, fn() -> Made, _, _); 4] = [
        ("a coil", samples::coil, 0.5 * 5.5 * 4.0 * PI, 4),
        ("a spring", samples::spring, 60.0 * PI * PI, 1),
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

struct Drafted {
    what: &'static str,
    build: Build,
    /// The same solid made another way for scx to draft, where it doesn't read solidcore's `build`.
    for_scx: Option<Build>,
    /// Points on the faces tilted.
    faces: Vec<Vec3>,
    volume: f64,
    area: f64,
    faces_left: usize,
    edges_left: usize,
}

/// Bodies with faces leaning in by 1 in 10 going up from z = 0, with the volume and area worked out
/// by hand.
fn drafts() -> [Drafted; 5] {
    let slab = || box_solid(Vec3::ZERO, v(10.0, 20.0, 30.0));
    let rod = || cylinder(Vec3::ZERO, Vec3::Z, 4.0, 5.0);
    // The length of a leaning line for 1 up, and the height over a round's centre at which a round
    // of radius 1 meets a wall leaning by 1 in 10.
    let slant = 1.01_f64.sqrt();
    let meets = 0.1 / slant;
    // That round between the cone and the top, 5 high: its centre's radius and its foot.
    let (centre, foot) = (3.6 - slant, 4.0 + meets);
    let at_foot = 4.0 - 0.1 * foot;
    let turned = PI / 2.0 - 0.1_f64.det_atan();
    let cap = (turned - meets / slant) / 2.0;
    // The rod with its rim rounded, turned from its half section: scx doesn't read the surface
    // solidcore's own round is handed over as, and solidcore doesn't draft beside this one.
    let turned_rod = || {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let rim = Seg2::Arc { center: Vec2::new(3.0, 4.0), radius: 1.0, start: 0.0, sweep: PI / 2.0 };
        let outer = Loop2 {
            segs: vec![line((0.0, 0.0), (4.0, 0.0)), line((4.0, 0.0), (4.0, 4.0)), rim, line((3.0, 5.0), (0.0, 5.0)), line((0.0, 5.0), (0.0, 0.0))],
        };
        let upright = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        revolve(&upright, &[Region2 { outer, holes: Vec::new() }], Vec2::ZERO, Vec2::Y, 2.0 * PI).map(|mut made| made.pop().unwrap())
    };
    [
        Drafted {
            what: "one side of a box 10 by 20 by 30",
            build: slab,
            for_scx: None,
            faces: vec![v(10.0, 10.0, 15.0)],
            volume: 5100.0,
            area: 1450.0 + 600.0 * slant,
            faces_left: 6,
            edges_left: 12,
        },
        Drafted {
            what: "its four sides",
            build: slab,
            for_scx: None,
            faces: vec![v(10.0, 10.0, 15.0), v(0.0, 10.0, 15.0), v(5.0, 0.0, 15.0), v(5.0, 20.0, 15.0)],
            volume: 3660.0,
            area: 256.0 + 1440.0 * slant,
            faces_left: 6,
            edges_left: 12,
        },
        Drafted {
            what: "a rod of radius 4, 5 high",
            build: rod,
            for_scx: None,
            faces: vec![v(4.0, 0.0, 2.5)],
            volume: PI * 5.0 / 3.0 * (16.0 + 14.0 + 12.25),
            area: PI * (16.0 + 12.25 + 37.5 * slant),
            faces_left: 3,
            edges_left: 3,
        },
        Drafted {
            what: "a hole of radius 3 through a block 10 high, wider going up",
            build: || {
                let block = box_solid(v(-10.0, -10.0, 0.0), v(10.0, 10.0, 10.0))?;
                Ok(boolean(&block, &cylinder(v(0.0, 0.0, -1.0), Vec3::Z, 3.0, 12.0)?, BoolOp::Cut)?.unwrap())
            },
            for_scx: None,
            faces: vec![v(3.0, 0.0, 5.0)],
            volume: 4000.0 - PI * 10.0 / 3.0 * (9.0 + 12.0 + 16.0),
            area: 1600.0 - 25.0 * PI + 70.0 * PI * slant,
            faces_left: 7,
            edges_left: 15,
        },
        Drafted {
            what: "the rod with its top rim rounded by 1, the round following",
            build: rod_with_a_round_rim,
            for_scx: Some(turned_rod),
            faces: vec![v(4.0, 0.0, 2.5)],
            // The cone up to the round's foot, and over it discs of radius centre + √(1 - w²) at the
            // height w over the round's centre.
            volume: PI * (64.0 - at_foot * at_foot * at_foot) / 0.3
                + PI * (centre * centre * (1.0 - meets) + 2.0 * centre * cap + (1.0 - meets) - (1.0 - meets * meets * meets) / 3.0),
            area: PI * (16.0 + (4.0 + at_foot) * foot * slant + centre * centre) + 2.0 * PI * (centre * turned + 1.0 - meets),
            faces_left: 4,
            edges_left: 5,
        },
    ]
}

/// scx drafts solidcore's bodies, taken over through the neutral model: solidcore measures the result
/// at the volume and area worked out by hand, the same as of its own draft, with the same names on the
/// same faces where both drafted the same body.
#[test]
fn a_draft_on_scx_is_the_one_by_hand_and_solidcores() {
    for case in drafts() {
        let what = case.what;
        let tilted = |body: &Body| draft(body, &case.faces, &Plane::XY, Vec3::Z, 0.1_f64.det_atan());
        let given = WorkKernel::solidcore().run(case.build).unwrap();
        let own = WorkKernel::solidcore().run(|| tilted(&given)).unwrap_or_else(|e| panic!("{what}: {e}"));
        let to_scx = case.for_scx.map_or_else(|| given.clone(), |build| WorkKernel::solidcore().run(build).unwrap());
        let made = asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), || tilted(&to_scx)));
        let made = made.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(made.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
        assert_eq!((made.face_count(), made.edge_count()), (case.faces_left, case.edges_left), "{what}");
        for (kernel, body) in [("scx", &made), ("solidcore", &own)] {
            assert!(body.validity().is_empty(), "{what}, {kernel}: {:?}", body.validity());
            let mass = measure_mass(body).unwrap();
            assert!((mass.volume - case.volume).abs() <= LINEAR * case.area, "{what}, {kernel}: volume {} for {}", mass.volume, case.volume);
            assert!((mass.area - case.area).abs() <= LINEAR * case.area, "{what}, {kernel}: area {} for {}", mass.area, case.area);
        }
        if case.for_scx.is_none() {
            assert_eq!(names(&made), names(&own), "{what}");
        }
    }
}

/// What solidcore wrote of one body and what scx's reader said to it.
#[derive(Debug)]
struct Handed {
    given: NeutralBody,
    read: Result<HandedOver, BackendError>,
}

/// scx's reader, keeping what it is given and what it answers.
#[derive(Debug, Default)]
struct Listening(Mutex<Option<Handed>>);

impl HeldKernel for Listening {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn from_neutral(&self, given: &NeutralBody) -> Option<Result<HandedOver, BackendError>> {
        let read = ScxKernel.from_neutral(given)?;
        *self.0.lock().unwrap() = Some(Handed { given: given.clone(), read: read.clone() });
        Some(read)
    }

    fn draft(&self, _: &dyn HeldBody, _: &[Vec3], _: &Plane, _: Vec3, _: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(Err(BackendError::Unsupported("only the reading is asked for".into())))
    }
}

/// scx giving this one body for whatever primitive it is asked for.
#[derive(Debug)]
struct Given(Arc<dyn HeldBody>);

impl HeldKernel for Given {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn primitive(&self, _: &Primitive) -> Option<Made> {
        Some(Ok(self.0.clone()))
    }
}

/// `body` as solidcore hands it to scx. A body remembers what a kernel made of it, a refusal too, so this
/// is for one that wasn't handed over before.
fn handed(body: &Body) -> Handed {
    let scx = Arc::new(Listening::default());
    let asked: Arc<dyn HeldKernel> = scx.clone();
    asked::with_fallback(Fallback::Refuse, || asked::with(asked, || draft(body, &[Vec3::ZERO], &Plane::XY, Vec3::Z, 0.1))).unwrap_err();
    scx.0.lock().unwrap().take().expect("the body was not handed over")
}

/// A rod whose rim solidcore rounded, by the ball's radius.
fn rod_with_a_round_rim() -> solidcraft_kernel::Result<Body> {
    fillet(&cylinder(Vec3::ZERO, Vec3::Z, 4.0, 5.0)?, &[v(4.0, 0.0, 5.0)], 1.0)
}

/// A rod that solidcore rounded isn't drafted by scx, whose reader refuses the round: to turn red
/// when it is read, and the rod is then drafted as [`drafts`] has it, without one of its own for scx.
#[test]
fn a_rod_rounded_by_solidcore_is_not_read_by_scx_yet() {
    let rod = WorkKernel::solidcore().run(rod_with_a_round_rim).unwrap();
    let tilted = asked::with_fallback(Fallback::Refuse, || {
        asked::with(Arc::new(ScxKernel), || draft(&rod, &[v(4.0, 0.0, 2.5)], &Plane::XY, Vec3::Z, 0.1_f64.det_atan()))
    });
    assert!(matches!(&tilted, Err(KernelError::Refused { op, kernel, .. }) if op == "draft" && kernel == NAME), "{tilted:?}");
    let another = WorkKernel::solidcore().run(rod_with_a_round_rim).unwrap();
    let refused = handed(&another).read.unwrap_err().into_kind();
    assert!(matches!(&refused, BackendError::Unsupported(why) if why.contains("cadir_unsupported")), "{refused:?}");
}

/// Which of solidcore's everyday rounds and chamfers scx reads: those along a straight edge, which are
/// cylinders, and a rim's chamfer, a cone. A round about a circle and a corner's ball are handed over
/// by their definitions, whole, and scx's reader takes no definition yet.
/// This test and the one above turn red when scx can read these faces: the cases then get their volumes.
#[test]
fn scx_reads_solidcores_straight_rounds_and_no_rims_or_corners_yet() {
    /// A block 20 by 10 by 5.
    fn block() -> solidcraft_kernel::Result<Body> {
        box_solid(Vec3::ZERO, v(20.0, 10.0, 5.0))
    }
    // What a ball of radius 1 leaves standing of the square it rounds.
    let corner = 1.0 - PI / 4.0;
    let all_round = [v(10.0, 0.0, 5.0), v(10.0, 10.0, 5.0), v(0.0, 5.0, 5.0), v(20.0, 5.0, 5.0)];
    // (the body, the definitions in it, its volume where scx reads it)
    let cases: [(_, solidcraft_kernel::Result<Body>, _, _); 8] = WorkKernel::solidcore().run(|| {
        let bored = || -> solidcraft_kernel::Result<Body> {
            Ok(boolean(&block()?, &cylinder(v(10.0, 5.0, -2.0), Vec3::Z, 2.0, 9.0)?, BoolOp::Cut)?.unwrap())
        };
        let on_it = || -> solidcraft_kernel::Result<Body> {
            Ok(boolean(&block()?, &cylinder(v(10.0, 5.0, 2.0), Vec3::Z, 2.0, 6.0)?, BoolOp::Union)?.unwrap())
        };
        let rod = || cylinder(Vec3::ZERO, Vec3::Z, 4.0, 5.0);
        [
            ("a block's edge", block().and_then(|b| fillet(&b, &all_round[..1], 1.0)), 0, 1000.0 - 20.0 * corner),
            // Over the centres the block is a smaller one at each height: its sides go in by t with
            // 1 - t = sqrt(1 - w w), and t is `corner` on the mean, its square 5/3 - pi/2.
            ("a block's top edges", block().and_then(|b| fillet(&b, &all_round, 1.0)), 0, 1000.0 - 60.0 * corner + 4.0 * (5.0 / 3.0 - PI / 2.0)),
            ("a block's corner", block().and_then(|b| fillet(&b, &[v(10.0, 0.0, 5.0), v(0.0, 5.0, 5.0), v(0.0, 0.0, 2.5)], 1.0)), 1, 0.0),
            ("a rod's rim", rod_with_a_round_rim(), 1, 0.0),
            ("a rod's two rims", rod().and_then(|b| fillet(&b, &[v(4.0, 0.0, 5.0), v(4.0, 0.0, 0.0)], 1.0)), 2, 0.0),
            ("a hole's rim", bored().and_then(|b| fillet(&b, &[v(12.0, 5.0, 5.0)], 1.0)), 1, 0.0),
            ("a boss's foot", on_it().and_then(|b| fillet(&b, &[v(12.0, 5.0, 5.0)], 1.0)), 1, 0.0),
            ("a rod's rim cut off", rod().and_then(|b| chamfer(&b, &[v(4.0, 0.0, 5.0)], 1.0)), 0, 64.0 * PI + 37.0 * PI / 3.0),
        ]
    });
    let mut wrong = Vec::new();
    for (what, body, definitions, volume) in cases {
        let handed = handed(&body.unwrap_or_else(|e| panic!("{what}: {e}")));
        let defined = handed.given.model.surfaces.iter().filter(|s| matches!(s.carrier, SurfaceCarrier::Defined(_))).count();
        // The circles at a round's ends are nets in solidcore's record too, and are named as that.
        let whole = handed.given.not_kept.iter().all(|lost| matches!((&lost.item, &lost.reason), (Item::Edge(_), NotKeptReason::FormParameters)));
        if defined != definitions || !whole {
            wrong.push(format!("{what}: {defined} definitions, not kept: {:?}", handed.given.not_kept));
        }
        match handed.read {
            Ok(read) if definitions == 0 => {
                let body = WorkKernel::only(Arc::new(Given(read.body))).run(|| box_solid(Vec3::ZERO, v(1.0, 1.0, 1.0)));
                let mass = measure_mass(&body.unwrap_or_else(|e| panic!("{what}: {e}"))).unwrap();
                if (mass.volume - volume).abs() > LINEAR * mass.area || !read.not_kept.is_empty() {
                    wrong.push(format!("{what}: volume {} for {volume}, not kept: {:?}", mass.volume, read.not_kept));
                }
            }
            Err(e) if definitions > 0 && matches!(e.kind(), BackendError::Unsupported(why) if why.contains("cadir_unsupported")) => {}
            other => wrong.push(format!("{what}: {:?}", other.map(|read| read.faces.len()))),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

struct Parted {
    what: &'static str,
    build: Build,
    /// A plane at this height, or the first face of the surface body made here.
    tool: Result<f64, Build>,
    /// The volume and area of each part, behind the tool first.
    parts: [(f64, f64); 2],
}

fn parted() -> [Parted; 4] {
    // A wall in from the left at y = 5, down round a quarter of radius 5 to x = 10, and on down.
    let bent = || {
        let wall = vec![
            Seg2::Line { a: Vec2::new(-10.0, 5.0), b: Vec2::new(5.0, 5.0) },
            Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI / 2.0, sweep: -PI / 2.0 },
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, -10.0) },
        ];
        extrude_sheet(&Plane::XY, &[wall], -1.0, 5.0)
    };
    let (inside, round) = (75.0 + 6.25 * PI, 10.0 + 2.5 * PI);
    [
        Parted {
            what: "a box 10 by 20 by 30 at a third",
            build: || box_solid(Vec3::ZERO, v(10.0, 20.0, 30.0)),
            tool: Ok(10.0),
            parts: [(2000.0, 1000.0), (4000.0, 1600.0)],
        },
        Parted {
            what: "a rod of radius 4, 5 high, at 2",
            build: || cylinder(Vec3::ZERO, Vec3::Z, 4.0, 5.0),
            tool: Ok(2.0),
            parts: [(32.0 * PI, 48.0 * PI), (48.0 * PI, 56.0 * PI)],
        },
        Parted {
            what: "a ball of radius 4, 2 over its middle",
            build: || sphere(Vec3::ZERO, 4.0),
            tool: Ok(2.0),
            parts: [(72.0 * PI, 60.0 * PI), (40.0 * PI / 3.0, 28.0 * PI)],
        },
        // The wall's faces look to the right of the way it is drawn, into the bend: outside the bend is behind it.
        Parted {
            what: "a block 15 by 15 by 4 along a bent wall",
            build: || box_solid(v(0.0, -5.0, 0.0), v(15.0, 10.0, 4.0)),
            tool: Err(bent),
            parts: [(4.0 * (225.0 - inside), 2.0 * (225.0 - inside) + 4.0 * (40.0 + round)), (4.0 * inside, 2.0 * inside + 4.0 * (20.0 + round))],
        },
    ]
}

/// scx splits solidcore's bodies, taken over through the neutral model: solidcore measures the parts at
/// the volumes and areas worked out by hand, in the order of its own parts, with the same names on the
/// same faces.
#[test]
fn a_split_on_scx_is_the_one_by_hand_and_solidcores() {
    for case in parted() {
        let what = case.what;
        let (body, sheet) = WorkKernel::solidcore().run(|| ((case.build)().unwrap(), case.tool.err().map(|build| build().unwrap())));
        let height = case.tool.unwrap_or_default();
        let cut = || match &sheet {
            Some(sheet) => split_body(&body, &SplitTool::Face { body: sheet, face: 0 }),
            None => split_body(&body, &SplitTool::Plane(Plane { origin: v(0.0, 0.0, height), ..Plane::XY })),
        };
        let own = WorkKernel::solidcore().run(cut).unwrap_or_else(|e| panic!("{what}: {e}"));
        let made = asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), cut)).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!((made.len(), own.len()), (2, 2), "{what}");
        for ((theirs, own), (volume, area)) in made.iter().zip(&own).zip(case.parts) {
            assert_eq!(theirs.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
            for (kernel, body) in [("scx", theirs), ("solidcore", own)] {
                assert!(body.validity().is_empty(), "{what}, {kernel}: {:?}", body.validity());
                let mass = measure_mass(body).unwrap();
                assert!((mass.volume - volume).abs() <= LINEAR * area, "{what}, {kernel}: volume {} for {volume}", mass.volume);
                assert!((mass.area - area).abs() <= LINEAR * area, "{what}, {kernel}: area {} for {area}", mass.area);
            }
            assert_eq!(names(theirs), names(own), "{what}");
        }
    }
}
