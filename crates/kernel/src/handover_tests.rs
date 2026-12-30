//! An operation sent to a kernel that reads the neutral model and not solidcore's record. The
//! loopback stands in for it, with its reader of records taken away, or what it gives of them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use cad_geom::vec_geom::Vec3Geom;
use solidcraft_kernel_api::history::FaceOrigin;
use solidcraft_kernel_api::nets::ConvertRefused;
use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::record::brep::Surface;
use solidcraft_kernel_api::{
    BackendError, BackendId, DefinitionKind, Exported, FilletTurn, HandedOver, HeldBody, HeldHistory, HeldKernel, HeldMesh, HeldTopology, Imported,
    Item, NeutralBody, NotKept, NotKeptReason, neutral as model,
};
use solidcraft_kernel_solidcore::adopt;
use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};

use crate::{Body, box_solid, fillet};

/// What the kernel does with a body it has read, and how often it was handed one.
struct Reader {
    change: fn(u32, HandedOver) -> Result<HandedOver, BackendError>,
    asked: AtomicU32,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader").field("asked", &self.asked).finish_non_exhaustive()
    }
}

impl HeldKernel for Reader {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn from_neutral(&self, given: &NeutralBody) -> Option<Result<HandedOver, BackendError>> {
        let nth = self.asked.fetch_add(1, Ordering::Relaxed);
        Some(LoopbackKernel.from_neutral(given)?.and_then(|read| (self.change)(nth, read)))
    }

    fn fillet(&self, body: &dyn HeldBody, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        LoopbackKernel.fillet(body, edges, radius, turn)
    }
}

fn reader(change: fn(u32, HandedOver) -> Result<HandedOver, BackendError>) -> Arc<Reader> {
    Arc::new(Reader { change, asked: AtomicU32::new(0) })
}

/// A block of 10 by 20 by 30, and the middle of its edge along x at the origin.
fn block() -> (Body, [Vec3; 1]) {
    (box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap(), [Vec3::new(5.0, 0.0, 0.0)])
}

/// Whether `body` is the block with that edge rounded by 2, whoever made it: the round takes
/// `(1 - π/4) r²` of each section, along 10.
fn is_the_round(body: &Body) {
    let want = 6000.0 - 10.0 * 4.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    let volume = crate::measure::measure_mass(body).unwrap().volume;
    assert!((volume - want).abs() < 1e-6, "{volume} != {want}");
    assert_eq!(body.face_count(), 7);
}

/// Whether the history of `got` names the faces of `solid`, the block, it was made from.
fn named_after(got: &Body, solid: &Body) {
    // Each face kept of the block lies on the plane of the face the history says it was.
    let history = got.history().expect("the operation's history");
    let mut kept = Vec::new();
    for (f, made) in history.faces.iter().enumerate() {
        match made.origins[..] {
            [FaceOrigin::Face { operand: 0, face }] => {
                let (is, was) = (got.planar_face(f).unwrap(), solid.planar_face(face).unwrap());
                let normal = was.x.cross(was.y);
                assert!(is.x.cross(is.y).dot(normal).abs() > 1.0 - 1e-12, "face {f} lies along face {face}");
                assert!((is.origin - was.origin).dot(normal).abs() < 1e-9, "face {f} lies on face {face}'s plane");
                kept.push(face);
            }
            [FaceOrigin::Edge { operand: 0, edge }] => {
                let topology = solid.topology();
                let ends = topology.edge_vertices(edge).expect("an edge with two ends");
                for p in ends.map(|v| solid.vertex_point(v as usize).unwrap()) {
                    assert!(p.y.abs() < 1e-9 && p.z.abs() < 1e-9, "the round is of the edge picked, not one through {p:?}");
                }
            }
            ref other => panic!("face {f} is made from {other:?}"),
        }
    }
    kept.sort_unstable();
    assert_eq!(kept, [0, 1, 2, 3, 4, 5], "each of the block's faces, once");
}

fn held(body: &Body) -> bool {
    body.held_body().is_some_and(|b| b.backend().0 == NAME)
}

#[test]
fn an_operation_runs_on_a_body_handed_over_in_the_neutral_model() {
    let (solid, edge) = block();
    let kernel = reader(|_, read| Ok(read));
    let (got, again) =
        crate::held_kernel::with(kernel.clone(), || (fillet(&solid, &edge, 2.0).unwrap(), fillet(&solid.clone(), &edge, 1.0).unwrap()));
    assert!(held(&got) && held(&again), "the kernel holds what it made");
    assert_eq!(kernel.asked.load(Ordering::Relaxed), 1, "handed over once, for both");
    is_the_round(&got);
    named_after(&got, &solid);
}

#[test]
fn what_did_not_cross_whole_is_named() {
    let (solid, edge) = block();
    let kernel = reader(|_, mut read| {
        read.not_kept.push(NotKept { item: Item::Face(4), kind: DefinitionKind::Offset, reason: NotKeptReason::NotCarried });
        Ok(read)
    });
    crate::held_kernel::with(kernel, || is_the_round(&fillet(&solid, &edge, 2.0).unwrap()));
    let lost: Vec<String> = adopt::kept_import(&solid, NAME).expect("handed over").not_kept().iter().map(ToString::to_string).collect();
    assert_eq!(lost, ["face 4: an offset surface whose definition is not carried"]);
}

#[test]
fn a_body_that_crossed_in_pieces_is_no_operand() {
    let joined = reader(|_, mut read| {
        let piece = read.faces[0].1;
        read.faces[1].1 = piece;
        Ok(read)
    });
    let split = reader(|_, mut read| {
        let first = read.faces[0].0;
        read.faces[1].0 = first;
        Ok(read)
    });
    for (what, kernel) in [("two faces become one", joined), ("one face becomes two", split)] {
        let (solid, edge) = block();
        let made = crate::held_kernel::with(kernel.clone(), || fillet(&solid, &edge, 2.0).unwrap());
        assert!(!held(&made), "{what}: solidcore makes it");
        is_the_round(&made);
        assert!(adopt::kept_import(&solid, NAME).is_none(), "{what}");
        assert_eq!(kernel.asked.load(Ordering::Relaxed), 1, "{what}");
    }
}

#[test]
fn a_hand_over_that_was_stopped_is_tried_again_and_one_that_failed_is_not() {
    let twice = |change| {
        let (solid, edge) = block();
        let kernel = reader(change);
        let made = crate::held_kernel::with(kernel.clone(), || [(); 2].map(|()| fillet(&solid, &edge, 2.0).unwrap()));
        made.iter().for_each(is_the_round);
        (made.map(|b| held(&b)), kernel.asked.load(Ordering::Relaxed))
    };
    assert_eq!(twice(|nth, read| if nth == 0 { Err(BackendError::Cancelled("reading".into())) } else { Ok(read) }), ([false, true], 2));
    assert_eq!(twice(|nth, read| if nth == 0 { Err(BackendError::Failed("no".into())) } else { Ok(read) }), ([false, false], 1));
}

/// A body whose kernel gives no record of it, or none for the reason `export` says.
#[derive(Debug)]
struct NoRecord {
    body: Arc<dyn HeldBody>,
    export: BackendError,
    change: fn(&mut NeutralBody),
    written: Arc<AtomicU32>,
}

impl HeldBody for NoRecord {
    fn backend(&self) -> BackendId {
        self.body.backend()
    }

    fn export(&self) -> Result<Exported, BackendError> {
        Err(self.export.clone())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn to_neutral(&self) -> Option<Result<NeutralBody, BackendError>> {
        self.written.fetch_add(1, Ordering::Relaxed);
        let mut given = self.body.to_neutral()?;
        if let Ok(given) = &mut given {
            (self.change)(given);
        }
        Some(given)
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        self.body.topology()
    }

    // An edge is picked on the kernel's own mesh of the body.
    fn tessellate(&self, chord: f64, angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        self.body.tessellate(chord, angle)
    }

    fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
        self.body.history()
    }
}

/// The kernel of [`Reader`], what it makes a [`NoRecord`].
#[derive(Debug)]
struct Recordless {
    export: BackendError,
    change: fn(&mut NeutralBody),
    written: Arc<AtomicU32>,
}

impl HeldKernel for Recordless {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn from_neutral(&self, given: &NeutralBody) -> Option<Result<HandedOver, BackendError>> {
        LoopbackKernel.from_neutral(given)
    }

    fn fillet(&self, body: &dyn HeldBody, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let made = LoopbackKernel.fillet(body, edges, radius, turn)?;
        let (export, change, written) = (self.export.clone(), self.change, self.written.clone());
        Some(made.map(|body| Arc::new(NoRecord { body, export, change, written }) as Arc<dyn HeldBody>))
    }
}

/// The block with its edge rounded by 2 by a kernel that does not give its record, the block, and
/// how often that kernel wrote it in the neutral model.
fn without_record(export: BackendError, change: fn(&mut NeutralBody)) -> (Body, Body, Arc<AtomicU32>) {
    let (solid, edge) = block();
    let written = Arc::new(AtomicU32::new(0));
    let kernel = Arc::new(Recordless { export, change, written: written.clone() });
    let got = crate::held_kernel::with(kernel, || fillet(&solid, &edge, 2.0).unwrap());
    assert!(held(&got), "the kernel holds what it made");
    assert_eq!(written.load(Ordering::Relaxed), 0, "no record is asked for yet");
    (got, solid, written)
}

fn no_records() -> BackendError {
    BackendError::Unsupported("this kernel gives no records".into())
}

/// The model as a kernel writes it that cannot say what the block's round is made from: the round
/// itself is a cylinder, and crosses as one.
fn round_not_kept(given: &mut NeutralBody) {
    let m = &given.model;
    let round = m.surfaces.iter().find(|s| matches!(s.carrier, model::SurfaceCarrier::Cylinder { .. })).expect("the round's cylinder");
    let face = m.faces.iter().find(|f| f.surface == round.id).expect("a face on it");
    let (id, _) = given.faces.iter().find(|(_, name)| *name == face.id).expect("a face of the body's");
    given.not_kept.push(NotKept { item: Item::Face(*id), kind: DefinitionKind::Blend, reason: NotKeptReason::NotCarried });
}

#[test]
fn solidcore_goes_on_with_a_body_whose_kernel_gives_no_record() {
    let (got, solid, written) = without_record(no_records(), round_not_kept);
    is_the_round(&got);
    named_after(&got, &solid);
    // The edge along x on the other side of the block, by solidcore.
    let both = fillet(&got, &[Vec3::new(5.0, 20.0, 30.0)], 2.0).unwrap();
    assert!(!held(&both), "solidcore makes it");
    let want = 6000.0 - 2.0 * 10.0 * 4.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    let volume = crate::measure::measure_mass(&both).unwrap().volume;
    assert!((volume - want).abs() < 1e-6, "{volume} != {want}");
    assert_eq!(both.face_count(), 8);
    assert_eq!(written.load(Ordering::Relaxed), 1, "written once, for all of it");
    // What the kernel could not write is named by the record's own face. (The round's two end arcs
    // are named too: they cross as arcs, and not on the parameters of their splines.)
    let faces: Vec<&NotKept> = adopt::record_not_kept(&got).iter().filter(|n| matches!(n.item, Item::Face(_))).collect();
    let [NotKept { item: Item::Face(f), kind: DefinitionKind::Blend, .. }] = faces[..] else { panic!("{faces:?}") };
    let surface = &got.record().faces[*f as usize].surface;
    assert!(matches!(surface, Surface::Cylinder { radius, .. } if (radius - 2.0).abs() < 1e-9), "{surface:?}");
    assert!(adopt::record_not_kept(&solid).is_empty());
}

#[test]
fn a_body_first_read_by_work_that_was_stopped_is_whole_for_the_next() {
    let (got, _, _) = without_record(no_records(), |_| ());
    let stop = solidcraft_kernel_solidcore::Stop::new();
    stop.stop();
    stop.within(|| got.require_brep("a job nobody waits for")).unwrap();
    is_the_round(&got);
}

/// The model as a kernel with an order of its own writes it: every list the other way round, a
/// solid's voids too, and each loop from its second edge.
fn listed_otherwise(given: &mut NeutralBody) {
    let m = &mut given.model;
    m.bodies.reverse();
    m.regions.reverse();
    m.regions.iter_mut().for_each(|r| r.shells[1..].reverse());
    m.shells.reverse();
    m.shells.iter_mut().for_each(|s| s.faces.reverse());
    m.faces.reverse();
    m.loops.reverse();
    for l in &mut m.loops {
        if let model::Boundary::Ring(ring) = &mut l.boundary {
            ring.rotate_left(1);
        }
    }
    m.coedges.reverse();
    m.edges.reverse();
    m.vertices.reverse();
    given.faces.reverse();
    given.edges.reverse();
}

#[test]
fn a_model_in_another_order_keeps_the_bodys_numbers() {
    // The block with a void, and beside it a ball and a block of 1 by 2 by 3.
    let corner = |x: f64| Vec3::new(x, 0.0, 0.0);
    let void = box_solid(Vec3::new(3.0, 5.0, 5.0), Vec3::new(7.0, 9.0, 25.0)).unwrap();
    let hollow = crate::boolean(&block().0, &void, crate::BoolOp::Cut).unwrap().unwrap();
    let ball = crate::sphere(Vec3::new(30.0, 0.0, 0.0), 3.0).unwrap();
    let small = box_solid(corner(40.0), Vec3::new(41.0, 2.0, 3.0)).unwrap();
    let solid = crate::ops::join_apart(&[hollow, ball, small]).unwrap().unwrap();
    let written = Arc::new(AtomicU32::new(0));
    let kernel = Arc::new(Recordless { export: no_records(), change: listed_otherwise, written: written.clone() });
    let got = crate::held_kernel::with(kernel, || fillet(&solid, &block().1, 2.0).unwrap());
    assert!(held(&got), "the kernel holds what it made");
    let round = 4.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    let want = 6000.0 - 4.0 * 4.0 * 20.0 + 36.0 * std::f64::consts::PI + 6.0 - 10.0 * round;
    let volume = |b: &Body| crate::measure::measure_mass(b).unwrap().volume;
    assert!((volume(&got) - want).abs() < 1e-6 * want, "{} != {want}", volume(&got));

    // The record has each face, edge and vertex where the kernel's own has it.
    let own = got.held_body().unwrap().as_any().downcast_ref::<NoRecord>().unwrap().body.export().unwrap().record;
    let record = got.record();
    let at = |v: &[f64; 3]| Vec3::new(v[0], v[1], v[2]);
    assert_eq!((record.faces.len(), record.edges.len(), record.vertices.len()), (own.faces.len(), own.edges.len(), own.vertices.len()));
    for (i, (is, was)) in record.vertices.iter().zip(&own.vertices).enumerate() {
        assert!((at(&is.point) - at(&was.point)).len() < 1e-6, "vertex {i} is at {:?}, not {:?}", is.point, was.point);
    }
    assert!(record.edges.iter().zip(&own.edges).all(|(is, was)| is.vertices == was.vertices), "each edge between its own vertices");
    // Each face kept is on the plane, or the ball, of the face the history says it was.
    let history = got.history().expect("the round's history");
    let mut kept = 0;
    for (f, made) in history.faces.iter().enumerate() {
        let [FaceOrigin::Face { operand: 0, face }] = made.origins[..] else { continue };
        kept += 1;
        match (got.planar_face(f), solid.planar_face(face)) {
            (Some(is), Some(was)) => {
                let normal = was.x.cross(was.y);
                assert!(is.x.cross(is.y).dot(normal).abs() > 1.0 - 1e-12, "face {f} lies along face {face}");
                assert!((is.origin - was.origin).dot(normal).abs() < 1e-6, "face {f} lies on face {face}'s plane");
            }
            (None, None) => {}
            (is, was) => panic!("face {f} is on {is:?}, and face {face} on {was:?}"),
        }
    }
    assert_eq!(kept, 19, "each face of the hollow block, the ball and the small block");

    // An edge picked on the small block is the small block's.
    let both = fillet(&got, &[Vec3::new(40.5, 0.0, 0.0)], 0.5).unwrap();
    assert!(!held(&both), "solidcore makes it");
    let less = 0.25 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert!((volume(&got) - volume(&both) - less).abs() < 1e-6, "{less} cut off the small block");
    assert_eq!(written.load(Ordering::Relaxed), 1, "written once, for all of it");
}

#[test]
fn a_body_that_comes_back_put_together_otherwise_or_failed_is_refused() {
    let swapped = |given: &mut NeutralBody| {
        let first = given.faces[0].1.clone();
        given.faces[0].1 = std::mem::replace(&mut given.faces[1].1, first);
    };
    let refused = |export: BackendError, change: fn(&mut NeutralBody), says: &str, writes: u32| {
        let (got, _, written) = without_record(export, change);
        let e = fillet(&got, &[Vec3::new(5.0, 20.0, 30.0)], 2.0).map(|_| ()).expect_err(says).to_string();
        assert!(e.contains("gives no record") && e.contains(says), "{e}");
        assert_eq!(written.load(Ordering::Relaxed), writes, "{says}");
    };
    refused(no_records(), swapped, "has no loop of the edges of loop 0 of the original's face 0", 1);
    // A kernel that gives records and failed at this one: its failure, and the model is not tried.
    refused(BackendError::Failed("this one went wrong".into()), |_| (), "this one went wrong", 0);
}

/// A body whose kernel says it was stopped the first `topology` times it is asked for its topology,
/// and the first `model` times it is to write it in the neutral model.
#[derive(Debug)]
struct Stopped {
    body: Arc<dyn HeldBody>,
    topology: AtomicU32,
    model: AtomicU32,
}

impl Stopped {
    fn new(body: Arc<dyn HeldBody>, topology: u32, model: u32) -> Arc<Stopped> {
        Arc::new(Stopped { body, topology: AtomicU32::new(topology), model: AtomicU32::new(model) })
    }

    /// Whether one of `left` is left, taken off.
    fn one_of(left: &AtomicU32) -> bool {
        left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok()
    }
}

impl HeldBody for Stopped {
    fn backend(&self) -> BackendId {
        self.body.backend()
    }

    fn export(&self) -> Result<Exported, BackendError> {
        self.body.export()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self.body.as_any()
    }

    fn to_neutral(&self) -> Option<Result<NeutralBody, BackendError>> {
        if Stopped::one_of(&self.model) {
            return Some(Err(BackendError::Cancelled("writing it".into())));
        }
        self.body.to_neutral()
    }

    fn counts(&self) -> Option<(usize, usize)> {
        self.body.counts()
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        if Stopped::one_of(&self.topology) {
            return Some(Err(BackendError::Cancelled("its topology".into())));
        }
        self.body.topology()
    }

    fn tessellate(&self, chord: f64, angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        self.body.tessellate(chord, angle)
    }
}

/// A kernel may say that it was stopped though nothing stops it here. That says nothing of the body:
/// solidcore goes on with it all the same. A kernel that says so each time gives no record.
#[test]
fn a_body_whose_kernel_says_it_was_stopped_is_asked_for_again() {
    let body = |topology, model| {
        let (got, _, written) = without_record(no_records(), |_| ());
        let own = got.held_body().unwrap().as_any().downcast_ref::<NoRecord>().unwrap().body.clone();
        Body::held(Arc::new(NoRecord { body: Stopped::new(own, topology, model), export: no_records(), change: |_| (), written }))
    };
    // The first ask for its topology is for the size of the body that is taken in, the next for its record.
    for (what, topology, model) in [("its topology", 2, 0), ("the model", 0, 1), ("both", 2, 1)] {
        let got = body(topology, model);
        got.require_brep(what).unwrap_or_else(|e| panic!("{what}: {e}"));
        is_the_round(&got);
    }
    for (what, topology, model) in [("its topology", 3, 0), ("writing it", 0, u32::MAX)] {
        let got = body(topology, model);
        for _ in 0..2 {
            let refused = got.require_brep("a fillet").expect_err("stopped each time").to_string();
            assert!(refused.contains("gives no record") && refused.contains(&format!("{what} cancelled")), "{refused}");
        }
    }
}

/// Cancelled work may be the first to read a body's record. The work stops, and the body has its
/// record for whoever asks next.
#[test]
fn a_body_first_read_by_cancelled_work_has_its_record_for_the_next() {
    let (got, _, written) = without_record(no_records(), |_| ());
    let stop = crate::Stop::new();
    stop.stop();
    let converted = stop.within(|| crate::nets::convert_to_nurbs(&got, &[0]));
    assert_eq!(written.load(Ordering::Relaxed), 1, "the cancelled work read the record");
    assert!(matches!(converted, Err(ConvertRefused::Stopped(_))), "{:?}", converted.err());
    got.require_brep("a fillet").unwrap_or_else(|e| panic!("after the cancelled work: {e}"));
    is_the_round(&got);
    assert_eq!(written.load(Ordering::Relaxed), 1, "and it is not made again");
}

/// A kernel that takes a body from its record, and is stopped each time it is to give the first one's topology.
#[derive(Debug, Default)]
struct RecordReader(AtomicU32);

impl HeldKernel for RecordReader {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn import(&self, exported: &Exported) -> Option<Result<Imported, BackendError>> {
        let nth = self.0.fetch_add(1, Ordering::Relaxed);
        let read = LoopbackKernel.import(exported)?;
        Some(read.map(|read| if nth == 0 { Imported { body: Stopped::new(read.body, u32::MAX, 0), ..read } } else { read }))
    }
}

/// The stop may come after the kernel took the body, from the model or from the record, when it is
/// asked for the topology of what it read.
#[test]
fn a_hand_over_stopped_at_the_topology_is_tried_again() {
    let from_model = reader(|nth, read| Ok(if nth == 0 { HandedOver { body: Stopped::new(read.body, u32::MAX, 0), ..read } } else { read }));
    let from_record = Arc::new(RecordReader::default());
    let cases: [(&str, Body, Arc<dyn HeldKernel>); 2] =
        [("read from the model", block().0, from_model), ("read from the record", block().0, from_record)];
    for (what, body, kernel) in &cases {
        let kernel = &**kernel;
        let (stopped, _) = adopt::import(body, kernel);
        assert!(stopped.is_err_and(|why| why.contains("its topology")), "{what}: stopped");
        assert!(adopt::kept_import(body, NAME).is_none(), "{what}: nothing is kept");
        let (again, asked) = adopt::import(body, kernel);
        assert!(again.unwrap_or_else(|e| panic!("{what}: {e}")).is_some() && asked, "{what}: asked again");
        assert!(adopt::kept_import(body, NAME).is_some(), "{what}: kept");
    }
}

/// Legs 6 and 6 from the path, along a line of 50, a quarter turn of radius 50 toward the first leg
/// and a line of 50.
fn bead() -> (solidcraft_kernel_api::Plane, solidcraft_kernel_api::Region2, [crate::PathSeg; 3]) {
    use solidcraft_kernel_api::{Loop2, Plane, Region2, Seg2, Vec2};
    let v = Vec3::new;
    let [a, b, c] = [Vec2::new(0.0, 0.0), Vec2::new(6.0, 0.0), Vec2::new(0.0, 6.0)];
    let segs = vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }, Seg2::Line { a: c, b: a }];
    let path = [
        crate::PathSeg::Line { a: v(0.0, 0.0, 0.0), b: v(50.0, 0.0, 0.0) },
        crate::PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: v(50.0, 50.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: std::f64::consts::FRAC_PI_2 },
        crate::PathSeg::Line { a: v(100.0, 50.0, 0.0), b: v(100.0, 100.0, 0.0) },
    ];
    let start = Plane { origin: v(0.0, 0.0, 0.0), x: v(0.0, 1.0, 0.0), y: v(0.0, 0.0, 1.0) };
    (start, Region2 { outer: Loop2 { segs }, holes: Vec::new() }, path)
}

/// The smooth sweep in a design that runs on another kernel is that kernel's body, with the same few
/// faces: three walls and two ends, three more walls where a tapered end's crease parts them. Its
/// volume is the area of 18 along the path its centroid draws, 2 mm toward the bend's centre
/// (100 + 48 π/2), less what the ends lose: a taper over 6 keeps a third of that length and a
/// rounded end two thirds, but for the tip.
#[test]
fn a_smooth_sweep_is_held_by_the_design_s_own_kernel() {
    use crate::held_kernel::WorkKernel;
    use crate::{PathEnd, sweep_smooth};
    let (start, region, path) = bead();
    let long = 100.0 + 48.0 * std::f64::consts::FRAC_PI_2;
    let square = [PathEnd::Square; 2];
    let kernel = reader(|_, read| Ok(read));
    let work = WorkKernel::only(kernel.clone());
    for (ends, faces, along, near) in [(square, 5, long, 1e-3), ([PathEnd::Taper(6.0), PathEnd::Round(6.0)], 8, long - 4.0 - 2.0, 5e-3)] {
        let sweep = || sweep_smooth(&start, &region, &path, 5e-3, ends).unwrap().expect("a smooth path");
        let (own, given) = (sweep(), work.run(sweep));
        assert!(held(&given) && !held(&own), "{ends:?}: the design's kernel holds it");
        let [a, b] = [&own, &given].map(|body| crate::measure::measure_mass(body).unwrap().volume);
        assert!((b - 18.0 * along).abs() < near * 18.0 * along, "{ends:?}: {b} for {}", 18.0 * along);
        assert!((a - b).abs() < 1e-9 * a, "{ends:?}: {b}, solidcore's {a}");
        assert_eq!([own.face_count(), given.face_count()], [faces; 2], "{ends:?}");
    }
    assert_eq!(kernel.asked.load(Ordering::Relaxed), 2, "each handed over once");
    // A corner is for the exact sweep, whoever holds the bodies.
    let aside = crate::PathSeg::Line { a: Vec3::new(50.0, 0.0, 0.0), b: Vec3::new(50.0, 50.0, 0.0) };
    assert!(work.run(|| sweep_smooth(&start, &region, &[path[0], aside], 5e-3, square)).unwrap().is_none());
    // A kernel that does not read the model has no solidcore body put in its design.
    let probe = WorkKernel::only(Arc::new(solidcraft_kernel_probe::ProbeKernel));
    let refused = probe.run(|| sweep_smooth(&start, &region, &path, 5e-3, square)).unwrap_err();
    assert!(matches!(refused, crate::KernelError::Refused { .. }), "{refused}");
}
