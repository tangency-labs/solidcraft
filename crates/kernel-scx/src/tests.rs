#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::FRAC_1_SQRT_2;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cad_geom::det::DetMath as _;
use scx_boolean::{BooleanError, BooleanOp};
use scx_brep::Document;
use solidcraft_kernel_api::history::{Change, EdgeOrigin, FaceOrigin};
use solidcraft_kernel_api::neutral::{BodyKind, EdgeCarrier, Model, SurfaceCarrier};
use solidcraft_kernel_api::op_values::SEAM_ANGLE;
use solidcraft_kernel_api::{
    BackendError, BoolOp, HandedOver, HeldBody, HeldKernel, HeldLoop, HeldShell, NeutralBody, Place, PlaceOn, Primitive, StoredBody, Vec3, watch,
};

use crate::{NAME, RELEASE, ScxBody, ScxKernel, store, with_cx};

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
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= ROUNDING), "{what}: {got:?}, not {want:?}");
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

fn read(given: &NeutralBody) -> Result<HandedOver, BackendError> {
    ScxKernel.from_neutral(given).expect("scx reads the model")
}

/// scx's own body through the model and back: every face and edge is one of the body read, and the
/// body is the same one.
#[test]
fn a_body_in_the_neutral_model_is_read_face_for_face() {
    for p in [BOX, CYLINDER, SPHERE, TORUS] {
        let b = made(p);
        let given = b.to_neutral().unwrap().unwrap();
        let back = read(&given).unwrap_or_else(|e| panic!("{p:?}: {e}"));
        let t = back.body.topology().unwrap().unwrap();
        let sorted = |mut ids: Vec<u64>| {
            ids.sort_unstable();
            ids
        };
        for (from, to, own, now) in [
            (back.faces.iter().map(|f| f.0).collect(), back.faces.iter().map(|f| f.1).collect(), given.faces.len(), t.faces.len()),
            (back.edges.iter().map(|e| e.0).collect(), back.edges.iter().map(|e| e.1).collect(), given.edges.len(), t.edges.len()),
        ] {
            assert_eq!(sorted(from), (0..own as u64).collect::<Vec<_>>(), "{p:?}");
            assert_eq!(sorted(to), (0..now as u64).collect::<Vec<_>>(), "{p:?}");
        }
        assert!(back.made_faces.is_empty() && back.made_edges.is_empty() && back.not_kept.is_empty(), "{p:?}: {back:?}");
        assert_eq!(t.regions.len(), 2, "{p:?}: the infinite region and the solid");
        for (was, is) in corners(&*b).into_iter().zip(corners(&*back.body)) {
            near("a corner read", is, was);
        }
        // A face lies on the surface its original lay on.
        let again = back.body.to_neutral().unwrap().unwrap();
        for (own, now) in &back.faces {
            let kind = |n: &NeutralBody, id: u64| {
                let name = &n.faces.iter().find(|f| f.0 == id).unwrap().1;
                let surface = &n.model.faces.iter().find(|f| f.id == *name).unwrap().surface;
                std::mem::discriminant(&n.model.surfaces.iter().find(|s| s.id == *surface).unwrap().carrier)
            };
            assert_eq!(kind(&given, *own), kind(&again, *now), "{p:?}");
        }
    }
}

/// The box without its last face, as the sheet it then is.
fn open_box() -> NeutralBody {
    let mut given = made(BOX).to_neutral().unwrap().unwrap();
    let (_, gone) = given.faces.pop().unwrap();
    given.model.faces.retain(|f| f.id != gone);
    given.model.shells.iter_mut().for_each(|s| s.faces.retain(|f| *f != gone));
    given.model.bodies[0].kind = BodyKind::Sheet;
    given
}

/// What scx would change or leave out is refused with its reason; an open shell is read as a sheet
/// only where a sheet is given.
#[test]
fn a_body_that_would_not_be_read_as_given_is_refused() {
    let sheet = read(&open_box()).unwrap();
    let t = sheet.body.topology().unwrap().unwrap();
    assert_eq!((t.faces.len(), t.regions.len()), (5, 1), "no solid");

    let said = |given: &NeutralBody| read(given).unwrap_err().to_string();
    let whole = made(BOX).to_neutral().unwrap().unwrap();
    let mut open = open_box();
    open.model.bodies[0].kind = BodyKind::Solid;
    assert!(read(&open).is_err(), "a solid with a hole in its shell");
    let mut two = whole.clone();
    two.model.bodies.push(two.model.bodies[0].clone());
    assert!(said(&two).contains("2 bodies"), "{}", said(&two));
    let mut wired = whole.clone();
    wired.model.shells[0].wire_edges.push(wired.model.edges[0].id.clone());
    assert!(said(&wired).contains("wire edge"), "{}", said(&wired));
    let mut stray = whole;
    stray.faces[0].1 = "no such face".into();
    assert!(said(&stray).contains("no such face"), "{}", said(&stray));
}

fn combined(a: Primitive, b: Primitive, op: BoolOp) -> Result<Option<Arc<dyn HeldBody>>, BackendError> {
    ScxKernel.boolean(&*made(a), &*made(b), op).expect("scx takes it")
}

/// A hole of radius 2 up through a box 10 by 20 by 30: the four sides are the box's own, its two
/// ends are its own cut by the hole, and the wall is the cylinder's; the box's edges stay, and the
/// two rims are where the wall meets the ends.
#[test]
fn a_cut_says_where_each_face_and_edge_came_from() {
    let slab = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 20.0, 30.0) };
    let drill = Primitive::Cylinder { base: v(5.0, 10.0, -5.0), axis: Vec3::Z, radius: 2.0, height: 40.0 };
    let (slab_faces, drill_faces) = (made(slab).history().unwrap().unwrap().faces, made(drill).history().unwrap().unwrap().faces);
    let role = |origin: &FaceOrigin| match *origin {
        FaceOrigin::Face { operand, face } => (operand, [&slab_faces, &drill_faces][operand][face].1.origins[0]),
        _ => panic!("{origin:?}"),
    };
    let cut = combined(slab, drill, BoolOp::Cut).unwrap().unwrap();
    let history = cut.history().unwrap().unwrap();
    assert_eq!((history.operands, history.faces.len(), history.edges.len()), (2, 7, 15));
    for (face, prov) in &history.faces {
        let [origin] = prov.origins.as_slice() else { panic!("face {face}: {prov:?}") };
        let want = match role(origin) {
            (0, FaceOrigin::Profile { .. }) => Change::Kept,
            (0, FaceOrigin::Cap { .. }) => Change::Modified,
            (1, FaceOrigin::Profile { segment: 0 }) => Change::Modified,
            other => panic!("face {face}: {other:?}"),
        };
        assert_eq!(prov.change, want, "face {face}: {origin:?}");
    }
    let mut own: Vec<usize> = Vec::new();
    let mut rims = 0;
    let mut seams = 0;
    for (edge, from) in &history.edges {
        match from.as_slice() {
            [EdgeOrigin::Edge { operand: 0, edge }] => own.push(*edge),
            [EdgeOrigin::Edge { operand: 1, .. }] => seams += 1,
            [EdgeOrigin::Meet { .. }] => rims += 1,
            other => panic!("edge {edge}: {other:?}"),
        }
    }
    own.sort_unstable();
    assert_eq!((own, rims, seams), ((0..12).collect(), 2, 1));
}

/// A cube with a box on its top that hangs over its front. The cube's front loses nothing, though the
/// box's sides cut its upper edge in three, and so do the box's sides, whose lower edges the cube's
/// edge cuts: only the cube's top and the box's bottom are less than they were, whichever is first.
#[test]
fn a_face_with_an_edge_cut_in_pieces_is_kept() {
    let cube = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) };
    let ledge = Primitive::Box { a: v(2.0, -2.0, 10.0), b: v(5.0, 5.0, 12.0) };
    for (what, a, b) in [("cube first", cube, ledge), ("ledge first", ledge, cube)] {
        let history = combined(a, b, BoolOp::Union).unwrap().unwrap().history().unwrap().unwrap();
        let changes = |of: usize| {
            let from = |origin: &FaceOrigin| matches!(origin, FaceOrigin::Face { operand, .. } if *operand == of);
            let mut all: Vec<String> =
                history.faces.iter().filter(|(_, p)| p.origins.iter().any(from)).map(|(_, p)| format!("{:?}", p.change)).collect();
            all.sort();
            all
        };
        assert_eq!(history.faces.len(), 12, "{what}");
        let want = ["Kept", "Kept", "Kept", "Kept", "Kept", "Modified"];
        assert_eq!([changes(0), changes(1)], [want, want], "{what}");
    }
}

/// A wall across a bar, with a shelf beside the bar on one side of the wall, level with its top. The
/// bar's top is left in two pieces: one becomes one face with the shelf's top, and the other, alone,
/// is still a piece of it.
#[test]
fn a_piece_is_one_where_the_other_took_in_more() {
    let bar = made(Primitive::Box { a: Vec3::ZERO, b: v(30.0, 10.0, 10.0) });
    let shelf = Primitive::Box { a: v(0.0, 10.0, 0.0), b: v(10.0, 20.0, 10.0) };
    let wall = Primitive::Box { a: v(10.0, -5.0, 0.0), b: v(20.0, 20.0, 15.0) };
    let tool = combined(shelf, wall, BoolOp::Union).unwrap().unwrap();
    let history = ScxKernel.boolean(&*bar, &*tool, BoolOp::Union).unwrap().unwrap().unwrap().history().unwrap().unwrap();
    let mut beside_a_merged_one = 0;
    for (face, prov) in &history.faces {
        let [origin] = prov.origins.as_slice() else { continue };
        let others: Vec<Change> = history.faces.iter().filter(|(f, p)| f != face && p.origins.contains(origin)).map(|(_, p)| p.change).collect();
        assert_eq!(prov.change == Change::Split, !others.is_empty(), "face {face}: {prov:?} beside {others:?}");
        beside_a_merged_one += usize::from(others.contains(&Change::Merged));
    }
    assert_eq!(beside_a_merged_one, 1);
}

/// The place of a note is where scx says, not where the words round it to.
#[test]
fn a_note_keeps_the_place_to_the_last_digit() {
    let at = 0.0004;
    let [low, high] = [Primitive::Box { a: v(-9.0, -9.0, -9.0), b: v(at, 0.0, 0.0) }, Primitive::Box { a: v(at, 0.0, 0.0), b: v(9.0, 9.0, 9.0) }];
    let notes = combined(low, high, BoolOp::Union).unwrap().unwrap().notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(note.text.contains("(0.000, 0.000, 0.000)"), "{}", note.text);
    let point = note.at[0].point.unwrap();
    near("the contact", [point.x, point.y, point.z], [at, 0.0, 0.0]);
}

#[test]
fn a_boolean_that_leaves_nothing_says_so() {
    let small = Primitive::Box { a: v(2.0, 3.0, 4.0), b: v(3.0, 4.0, 5.0) };
    let round = Primitive::Box { a: Vec3::ZERO, b: v(20.0, 20.0, 20.0) };
    assert!(combined(small, round, BoolOp::Cut).unwrap().is_none());
    let far = Primitive::Box { a: v(50.0, 0.0, 0.0), b: v(60.0, 10.0, 10.0) };
    assert!(combined(small, far, BoolOp::Intersect).unwrap().is_none());
}

/// Two boxes that share one corner and nothing else are joined, with a note that names the point
/// they hold together by. Joined where they overlap, they have none.
#[test]
fn a_join_at_a_single_point_comes_with_a_note() {
    let one = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) };
    let next = |from: f64| Primitive::Box { a: v(from, from, from), b: v(20.0, 20.0, 20.0) };
    let joined = combined(one, next(10.0), BoolOp::Union).unwrap().unwrap();
    assert_eq!(joined.topology().unwrap().unwrap().faces.len(), 12);
    let notes = joined.notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(note.text.contains("a single point, (10.000, 10.000, 10.000)"), "{note:?}");
    assert_eq!(note.at, [Place { on: PlaceOn::Made, point: Some(v(10.0, 10.0, 10.0)), edge: None, face: None }]);
    assert_eq!(combined(one, next(5.0), BoolOp::Union).unwrap().unwrap().notes(), []);
}

/// Two boxes 0.000005 mm apart are joined as if they touched, and the note names the filled gap with
/// its size: some thickness, no more than the resolution of 0.00001 mm, over the one face of 100 mm²
/// it lies on. A join of that body with a third doesn't say it again.
#[test]
fn a_gap_that_is_filled_is_noted_with_its_size() {
    let one = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) };
    let next = Primitive::Box { a: v(10.000005, 0.0, 0.0), b: v(20.0, 10.0, 10.0) };
    let joined = combined(one, next, BoolOp::Union).unwrap().unwrap();
    let notes = joined.notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(note.text.contains("gap") && note.text.contains("was filled"), "{note:?}");
    // The number that stands before `unit`.
    let before = |unit: &str| -> f64 {
        let (left, _) = note.text.split_once(unit).unwrap_or_else(|| panic!("no{unit}: {note:?}"));
        left.rsplit(' ').next().unwrap().parse().unwrap()
    };
    let (thick, area) = (before(" mm thick"), before(" mm²"));
    assert!(thick > 0.0 && thick <= 1e-5, "{note:?}");
    assert!((area - 100.0).abs() <= 0.01, "{note:?}");
    let third = made(Primitive::Box { a: v(5.0, 5.0, 5.0), b: v(8.0, 8.0, 15.0) });
    let more = ScxKernel.boolean(&*joined, &*third, BoolOp::Union).unwrap().unwrap().unwrap();
    assert_eq!(more.notes(), []);
}

#[test]
fn a_sheet_is_no_operand_yet() {
    let sheet = read(&open_box()).unwrap().body;
    let solid = made(SPHERE);
    for (a, b) in [(&sheet, &solid), (&solid, &sheet)] {
        let e = ScxKernel.boolean(&**a, &**b, BoolOp::Union).unwrap().unwrap_err();
        assert!(matches!(&e, BackendError::Unsupported(why) if why.contains("sheet")), "{e}");
    }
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

/// A cancel that comes from another thread, this long after a call began. It never answers
/// `cancelled`, so only a kernel that asked to be told of it stops.
struct StopsAfter(Duration);

impl watch::Watch for StopsAfter {
    fn cancelled(&self) -> bool {
        false
    }
    fn on_cancel(&self, hook: &Arc<dyn Fn() + Send + Sync>) {
        let (after, hook) = (self.0, Arc::downgrade(hook));
        std::thread::spawn(move || {
            std::thread::sleep(after);
            if let Some(hook) = hook.upgrade() {
                hook();
            }
        });
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

/// Twelve bars cut across by twelve others, 144 crossings in one call, with a cancel after a tenth
/// of the time the whole cut takes: scx itself ends the call as cancelled, without a result. On a
/// busy machine the cancel can come too late to find the call at work; then it is tried again.
#[test]
fn a_cancel_ends_a_call_that_is_under_way() {
    const BARS: usize = 12;
    let bars = |bar: fn(f64) -> Primitive| {
        let join = |a: Arc<dyn HeldBody>, i: usize| ScxKernel.boolean(&*a, &*made(bar(3.0 * i as f64)), BoolOp::Union).unwrap().unwrap().unwrap();
        let all = (1..BARS).fold(made(bar(0.0)), join);
        assert_eq!(all.topology().unwrap().unwrap().faces.len(), 6 * BARS);
        all
    };
    let rows = bars(|at| Primitive::Box { a: v(0.0, at, 0.0), b: v(36.0, at + 1.0, 1.0) });
    let columns = bars(|at| Primitive::Box { a: v(at + 1.0, -1.0, -1.0), b: v(at + 2.0, 36.0, 2.0) });
    // The faces the cut leaves, or whether scx says it was cancelled, and what the adapter makes of it.
    let cut = || {
        let mut scx_says = None;
        let adapter_says = with_cx("cut", &Document::default(), |cx| {
            let done = scx_boolean::boolean(ours(&*rows).brep(), ours(&*columns).brep(), BooleanOp::Subtract, cx);
            scx_says = Some(done.map(|done| done.body.faces().len()).map_err(|e| matches!(e, BooleanError::Cancelled)));
            Ok(())
        });
        (scx_says, adapter_says)
    };

    let begun = Instant::now();
    assert_eq!(cut(), (Some(Ok(6 * BARS * (BARS + 1))), Ok(())));
    let watch = Arc::new(StopsAfter(begun.elapsed() / 10));

    let ended = (0..10).map(|_| watch::watching(watch.clone(), cut)).find(|(scx_says, _)| *scx_says == Some(Err(true)));
    let (_, adapter_says) = ended.expect("a cancel ends the call");
    assert!(matches!(adapter_says, Err(BackendError::Cancelled(_))), "{adapter_says:?}");
}

/// One scx release for all of it, the one a stored body is marked with.
#[test]
fn the_release_named_is_the_one_pinned() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).unwrap();
    let pins: Vec<&str> = manifest.lines().filter(|l| l.starts_with("scx-")).filter_map(|l| l.split_once(" = ")).map(|(_, pin)| pin).collect();
    assert!(!pins.is_empty());
    assert!(pins.iter().all(|pin| *pin == format!("\"={RELEASE}\"")), "{pins:?}, and this crate says {RELEASE}");
}
