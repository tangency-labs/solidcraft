#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

use cad_geom::det::DetMath as _;
use solidcraft_kernel_api::history::{Change, FaceOrigin};
use solidcraft_kernel_api::neutral::{EdgeCarrier, Model, SurfaceCarrier};
use solidcraft_kernel_api::op_values::SEAM_ANGLE;
use solidcraft_kernel_api::{BackendError, HeldBody, HeldKernel, HeldLoop, HeldShell, Primitive, StoredBody, Vec3, watch};

use crate::{NAME, RELEASE, ScxBody, ScxKernel, store};

/// How far a coordinate of these bodies, tens of millimetres across, may be out by rounding.
const ROUNDING: f64 = 1e-12;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The box from (1, 2, 3) to (11, 22, 33), its corners given the other way about.
const BOX: Primitive = Primitive::Box { a: Vec3::new(11.0, 2.0, 33.0), b: Vec3::new(1.0, 22.0, 3.0) };
const CYLINDER: Primitive = Primitive::Cylinder { base: Vec3::new(1.0, 2.0, 3.0), axis: Vec3::new(0.0, 0.0, 2.0), radius: 4.0, height: 5.0 };
const SPHERE: Primitive = Primitive::Sphere { center: Vec3::new(1.0, 2.0, 3.0), radius: 4.0 };
const TORUS: Primitive = Primitive::Torus { center: Vec3::new(1.0, 2.0, 3.0), major: 5.0, minor: 2.0 };

fn made(p: Primitive) -> Arc<dyn HeldBody> {
    ScxKernel.primitive(&p).expect("scx takes it").unwrap_or_else(|e| panic!("{p:?}: {e}"))
}

fn refused(p: Primitive) -> BackendError {
    ScxKernel.primitive(&p).expect("scx takes it").expect_err("scx refuses it")
}

fn ours(b: &dyn HeldBody) -> &ScxBody {
    b.as_any().downcast_ref().expect("scx holds it")
}

fn near(what: &str, got: [f64; 3], want: [f64; 3]) {
    let off = got.iter().zip(want).map(|(g, w)| (g - w).abs()).fold(0.0, f64::max);
    assert!(off <= ROUNDING, "{what}: {got:?}, not {want:?}");
}

/// The body's vertices, sorted by x, then y, then z, each coordinate to a thousandth.
fn corners(b: &dyn HeldBody) -> Vec<[f64; 3]> {
    let mut all: Vec<[f64; 3]> = model(b).vertices.iter().map(|v| v.point).collect();
    all.sort_by_key(|p| p.map(|c| (c * 1e3).round() as i64));
    all
}

fn model(b: &dyn HeldBody) -> Model {
    b.to_neutral().unwrap().unwrap().model
}

/// The one surface of `m` that `pick` takes.
fn one<T>(m: &Model, pick: impl Fn(&SurfaceCarrier) -> Option<T>) -> T {
    let mut found: Vec<T> = m.surfaces.iter().filter_map(|s| pick(&s.carrier)).collect();
    assert_eq!(found.len(), 1);
    found.pop().unwrap()
}

/// Faces, edges and vertices, and one solid whose shell every face bounds, its normal outwards.
#[test]
fn each_primitive_is_one_solid_with_its_faces_edges_and_vertices() {
    for (p, faces, edges, vertices) in [(BOX, 6, 12, 8), (CYLINDER, 3, 3, 2), (SPHERE, 1, 1, 2), (TORUS, 1, 2, 1)] {
        let b = made(p);
        assert_eq!(b.backend().0, NAME);
        let t = b.topology().unwrap().unwrap();
        assert_eq!((t.faces.len(), t.edges.len(), corners(&*b).len()), (faces, edges, vertices), "{p:?}");
        assert!((0..).zip(&t.faces).all(|(i, f)| f.id == i) && (0..).zip(&t.edges).all(|(i, e)| e.id == i), "{p:?}");
        assert_eq!(t.regions.iter().map(|r| r.void).collect::<Vec<_>>(), [false, false], "{p:?}: the infinite region, then the solid, and no void");
        for region in &t.regions {
            let [HeldShell::Faces { faces: used, wires }] = region.shells.as_slice() else { panic!("{p:?}: {region:?}") };
            assert!(wires.is_empty());
            assert_eq!(used.len(), faces, "{p:?}");
            assert!(used.iter().all(|(_, out)| *out), "{p:?}: {used:?}");
        }
        // Every edge is used twice, once each way: the body is closed, and a seam's face uses it twice.
        let uses: Vec<(u64, bool)> = t
            .faces
            .iter()
            .flat_map(|f| &f.loops)
            .flat_map(|l| match l {
                HeldLoop::Edges(uses) => uses.clone(),
                HeldLoop::Vertex(at) => panic!("{p:?}: a loop at vertex {at} alone"),
            })
            .collect();
        for e in &t.edges {
            for way in [true, false] {
                assert_eq!(uses.iter().filter(|u| **u == (e.id, way)).count(), 1, "{p:?}: edge {}", e.id);
            }
        }
    }
}

/// The numbers asked for are the numbers held: no measure that could be wrong in the same way.
#[test]
fn the_model_holds_the_numbers_asked_for() {
    let mut want: Vec<[f64; 3]> = Vec::new();
    for x in [1.0, 11.0] {
        for y in [2.0, 22.0] {
            want.extend([3.0, 33.0].map(|z| [x, y, z]));
        }
    }
    for (got, want) in corners(&*made(BOX)).into_iter().zip(want) {
        near("a corner of the box", got, want);
    }

    let (frame, radius) = one(&model(&*made(CYLINDER)), |s| match s {
        SurfaceCarrier::Cylinder { frame, radius } => Some((*frame, *radius)),
        _ => None,
    });
    assert_eq!(radius, 4.0);
    near("the cylinder's axis", frame.axis, [0.0, 0.0, 1.0]);
    assert_eq!([frame.origin[0], frame.origin[1]], [1.0, 2.0], "its axis goes through its base");

    let (frame, radius) = one(&model(&*made(SPHERE)), |s| match s {
        SurfaceCarrier::Sphere { frame, radius } => Some((*frame, *radius)),
        _ => None,
    });
    assert_eq!((frame.origin, radius), ([1.0, 2.0, 3.0], 4.0));

    let (frame, major, minor) = one(&model(&*made(TORUS)), |s| match s {
        SurfaceCarrier::Torus { frame, major, minor } => Some((*frame, *major, *minor)),
        _ => None,
    });
    assert_eq!((frame.origin, major, minor), ([1.0, 2.0, 3.0], 5.0, 2.0));
    near("the torus's axis", frame.axis, [0.0, 0.0, 1.0]);
}

/// The seams start where solidcore starts them: a cylinder's at `SEAM_ANGLE` from its frame's x
/// axis, a sphere's and a torus's on the world's x axis.
#[test]
fn seams_are_where_solidcore_has_them() {
    let (c, s) = (SEAM_ANGLE.det_cos(), SEAM_ANGLE.det_sin());
    let (x, y) = (1.0 + 4.0 * c, 2.0 + 4.0 * s);
    let upright = corners(&*made(CYLINDER));
    near("the foot of the seam", upright[0], [x, y, 3.0]);
    near("its top", upright[1], [x, y, 8.0]);
    let down = made(Primitive::Cylinder { base: v(1.0, 2.0, 3.0), axis: Vec3::Z, radius: 4.0, height: -5.0 });
    near("the foot of one built downwards", corners(&*down)[0], [x, y, -2.0]);
    near("its base", corners(&*down)[1], [x, y, 3.0]);
    // Along the world's x axis the frame's x is Z × X = Y, and its y X × Y = Z.
    let lying = made(Primitive::Cylinder { base: Vec3::ZERO, axis: Vec3::X, radius: 4.0, height: 5.0 });
    near("the foot of one lying down", corners(&*lying)[0], [0.0, 4.0 * c, 4.0 * s]);
    near("its other end", corners(&*lying)[1], [5.0, 4.0 * c, 4.0 * s]);

    near("the vertex of the torus", corners(&*made(TORUS))[0], [8.0, 2.0, 3.0]);
    let ball = made(SPHERE);
    near("the south pole", corners(&*ball)[0], [1.0, 2.0, -1.0]);
    near("the north pole", corners(&*ball)[1], [1.0, 2.0, 7.0]);
    let seam = ours(&*ball).brep().edges().find_map(|e| match e.shape() {
        scx_brep::EdgeShape::Curve { curve, interval } => Some(curve.point(0.5 * (interval.min() + interval.max()))),
        _ => None,
    });
    let middle = seam.unwrap();
    near("the middle of the sphere's seam", [middle.x, middle.y, middle.z], [5.0, 2.0, 3.0]);
}

/// Each face says which part of the profile it was swept from, as solidcore's own does, checked
/// here by where the face lies.
#[test]
fn faces_carry_their_roles() {
    let normal_of = |b: &dyn HeldBody, face: u64| {
        let n = b.to_neutral().unwrap().unwrap();
        let name = &n.faces.iter().find(|(id, _)| *id == face).unwrap().1;
        let face = n.model.faces.iter().find(|f| f.id == *name).unwrap();
        let surface = n.model.surfaces.iter().find(|s| s.id == face.surface).unwrap();
        let out = if face.sense == solidcraft_kernel_api::neutral::Sense::Forward { 1.0 } else { -1.0 };
        match &surface.carrier {
            SurfaceCarrier::Plane { frame } => Some(frame.axis.map(|c| (c * out).round() as i32)),
            _ => None,
        }
    };
    let roles = |p: Primitive| {
        let b = made(p);
        let history = b.history().unwrap().unwrap();
        assert_eq!(history.operands, 0);
        assert_eq!(history.edges.len(), b.topology().unwrap().unwrap().edges.len());
        assert!(history.edges.iter().all(|(_, from)| from.is_empty()));
        let mut all: Vec<(FaceOrigin, Option<[i32; 3]>)> = Vec::new();
        for (face, prov) in &history.faces {
            assert_eq!(prov.change, Change::Generated);
            assert_eq!(prov.origins.len(), 1);
            all.push((prov.origins[0], normal_of(&*b, *face)));
        }
        all.sort();
        all
    };
    let side = |segment| FaceOrigin::Profile { segment };
    let cap = |end| FaceOrigin::Cap { end };
    let sorted = |mut all: Vec<(FaceOrigin, Option<[i32; 3]>)>| {
        all.sort();
        all
    };
    let sides = [(0, [0, -1, 0]), (1, [1, 0, 0]), (2, [0, 1, 0]), (3, [-1, 0, 0])].map(|(segment, n)| (side(segment), Some(n)));
    let caps = [(cap(false), Some([0, 0, -1])), (cap(true), Some([0, 0, 1]))];
    assert_eq!(roles(BOX), sorted(sides.into_iter().chain(caps).collect()));
    assert_eq!(roles(CYLINDER), sorted(vec![(side(0), None), caps[0], caps[1]]));
    // Built downwards, the cap at the base is the upper one.
    let down = Primitive::Cylinder { base: v(1.0, 2.0, 3.0), axis: Vec3::Z, radius: 4.0, height: -5.0 };
    assert_eq!(roles(down), sorted(vec![(side(0), None), (cap(false), Some([0, 0, 1])), (cap(true), Some([0, 0, -1]))]));
    assert_eq!(roles(SPHERE), [(side(0), None)]);
    assert_eq!(roles(TORUS), [(side(0), None)]);
}

/// Every edge runs on a curve between two parameters, and nothing in the model is a stand-in.
#[test]
fn every_face_and_edge_crosses_by_its_own_id() {
    for p in [BOX, CYLINDER, SPHERE, TORUS] {
        let b = made(p);
        let (t, n) = (b.topology().unwrap().unwrap(), b.to_neutral().unwrap().unwrap());
        assert!(n.not_kept.is_empty());
        // In the model's own order, each once.
        let sorted = |mut ids: Vec<u64>| {
            ids.sort_unstable();
            ids
        };
        assert_eq!(sorted(n.faces.iter().map(|f| f.0).collect()), t.faces.iter().map(|f| f.id).collect::<Vec<_>>(), "{p:?}");
        assert_eq!(sorted(n.edges.iter().map(|e| e.0).collect()), t.edges.iter().map(|e| e.id).collect::<Vec<_>>(), "{p:?}");
        assert_eq!((n.model.faces.len(), n.model.edges.len()), (t.faces.len(), t.edges.len()), "{p:?}");
        assert!(n.model.edges.iter().all(|e| matches!(e.carrier, EdgeCarrier::Bounded { .. })), "{p:?}");
        assert!(matches!(b.export(), Err(BackendError::Unsupported(_))), "{p:?}: scx writes no record");
    }
}

#[test]
fn a_stored_body_comes_back_as_it_was() {
    for p in [BOX, CYLINDER, SPHERE, TORUS] {
        let b = made(p);
        let stored = b.store().unwrap().unwrap();
        assert_eq!(Some(&stored.version), ScxKernel.version().as_ref());
        let back = ScxKernel.restore(&stored).unwrap().unwrap();
        assert_eq!(back.topology().unwrap().unwrap(), b.topology().unwrap().unwrap(), "{p:?}");
        assert_eq!(back.to_neutral().unwrap().unwrap(), b.to_neutral().unwrap().unwrap(), "{p:?}");
        assert_eq!(back.store().unwrap().unwrap(), stored, "{p:?}");
    }
}

/// Bytes another version wrote, or that are cut short, are a cache miss with a reason.
#[test]
fn a_body_of_another_version_or_cut_short_is_not_read() {
    let stored = made(BOX).store().unwrap().unwrap();
    let other = StoredBody { version: "0.0.1, record 1".into(), bytes: stored.bytes.clone() };
    let why = ScxKernel.restore(&other).unwrap().unwrap_err().to_string();
    assert!(why.contains("0.0.1, record 1") && why.contains(&store::version()), "{why}");
    let cut = StoredBody { bytes: stored.bytes[..stored.bytes.len() / 2].to_vec(), ..stored };
    assert!(ScxKernel.restore(&cut).unwrap().is_err());
}

/// A quarter turn about z, then a shift: (x, y, z) goes to (100 - y, x, z + 7).
#[test]
fn a_moved_body_is_the_same_body_elsewhere() {
    let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 7.0, 1.0]];
    for p in [BOX, CYLINDER, SPHERE, TORUS] {
        let b = made(p);
        let moved = b.moved(quarter).unwrap().unwrap();
        assert_eq!(moved.topology().unwrap().unwrap(), b.topology().unwrap().unwrap(), "{p:?}: numbered alike");
        for (was, is) in model(&*b).vertices.iter().zip(&model(&*moved).vertices) {
            let [x, y, z] = was.point;
            near("a moved vertex", is.point, [100.0 - y, x, z + 7.0]);
        }
    }
    let moved = made(TORUS).moved(quarter).unwrap().unwrap();
    let (frame, major, minor) = one(&model(&*moved), |s| match s {
        SurfaceCarrier::Torus { frame, major, minor } => Some((*frame, *major, *minor)),
        _ => None,
    });
    near("the moved torus's centre", frame.origin, [98.0, 1.0, 10.0]);
    assert_eq!((major, minor), (5.0, 2.0));
    // An eighth of a turn is no exact matrix, and still a rotation.
    let r = FRAC_1_SQRT_2;
    let eighth = [[r, r, 0.0, 0.0], [-r, r, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let turned = made(Primitive::Sphere { center: v(2.0, 0.0, 0.0), radius: 1.0 }).moved(eighth).unwrap().unwrap();
    near("the turned pole", corners(&*turned)[0], [2.0 * r, 2.0 * r, -1.0]);
}

/// A mirror image, a scaling and a shear are no moves: the kernel says so by declining.
#[test]
fn only_a_rigid_motion_moves_a_body() {
    let of = |x: [f64; 4], y: [f64; 4]| [x, y, [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let (x, y) = ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]);
    let b = made(BOX);
    assert!(b.moved(of(x, y)).unwrap().is_ok());
    for (what, matrix) in [
        ("a mirror image", of([-1.0, 0.0, 0.0, 0.0], y)),
        ("a scaling", of([2.0, 0.0, 0.0, 0.0], y)),
        ("a shear", of(x, [0.5, 1.0, 0.0, 0.0])),
        ("a perspective", of([1.0, 0.0, 0.0, 0.5], y)),
        ("no number", of([f64::NAN, 0.0, 0.0, 0.0], y)),
    ] {
        assert!(b.moved(matrix).is_none(), "{what}");
    }
}

/// What has no solid is refused as wrong input; a wedge is not made here yet, and is declined.
#[test]
fn sizes_without_a_solid_are_refused() {
    let o = Vec3::ZERO;
    for p in [
        Primitive::Box { a: o, b: v(1.0, 0.0, 1.0) },
        Primitive::Box { a: o, b: v(1.0, f64::NAN, 1.0) },
        Primitive::Box { a: v(f64::INFINITY, 0.0, 0.0), b: v(1.0, 1.0, 1.0) },
        Primitive::Cylinder { base: o, axis: o, radius: 1.0, height: 1.0 },
        Primitive::Cylinder { base: o, axis: Vec3::Z, radius: 0.0, height: 1.0 },
        Primitive::Cylinder { base: o, axis: Vec3::Z, radius: 1.0, height: 0.0 },
        Primitive::Sphere { center: o, radius: -1.0 },
        Primitive::Sphere { center: v(0.0, f64::NAN, 0.0), radius: 1.0 },
        Primitive::Torus { center: o, major: 2.0, minor: 3.0 },
        Primitive::Torus { center: o, major: 2.0, minor: 2.0 },
        Primitive::Torus { center: o, major: 2.0, minor: 0.0 },
        Primitive::Torus { center: o, major: f64::NAN, minor: 1.0 },
    ] {
        assert!(matches!(refused(p), BackendError::Invalid(_)), "{p:?}: {:?}", refused(p));
    }
    let wedge = Primitive::Wedge { corner: o, size: v(1.0, 1.0, 1.0), top_x: [0.0, 1.0], top_z: [0.0, 1.0] };
    assert!(ScxKernel.primitive(&wedge).is_none());
}

#[test]
fn cancelled_work_makes_nothing() {
    struct Stopped;
    impl watch::Watch for Stopped {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    watch::watching(Arc::new(Stopped), || assert!(matches!(refused(SPHERE), BackendError::Cancelled(_))));
}

/// One scx release for all of it, the one a stored body is marked with.
#[test]
fn the_release_named_is_the_one_pinned() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).unwrap();
    let pins: Vec<&str> = manifest.lines().filter(|l| l.starts_with("scx-")).filter_map(|l| l.split_once(" = ")).map(|(_, pin)| pin).collect();
    assert!(!pins.is_empty());
    assert!(pins.iter().all(|pin| *pin == format!("\"={RELEASE}\"")), "{pins:?}, and this crate says {RELEASE}");
}
