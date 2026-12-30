//! Bodies scx makes for the router, read by solidcore through the neutral model: here, since only
//! the composition root sees scx and solidcore together.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;
use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_kernel::api::record::brep::{Brep, Surface};
use solidcraft_kernel::held_kernel::WorkKernel;
use solidcraft_kernel::{Body, KernelError, box_solid, cylinder, measure_mass, sphere, torus, wedge};
use solidcraft_kernel_scx::{NAME, ScxKernel};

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
