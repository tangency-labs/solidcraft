//! An operation sent to a kernel that reads the neutral model and not solidcore's record. The
//! loopback stands in for it, with its reader of records taken away.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use cad_geom::vec_geom::Vec3Geom;
use solidcraft_kernel_api::history::FaceOrigin;
use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::{
    BackendError, BackendId, DefinitionKind, Exported, FilletTurn, HandedOver, HeldBody, HeldKernel, HeldTopology, Imported, Item, NeutralBody,
    NotKept, NotKeptReason,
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

/// A body whose kernel is stopped the next time it is asked for its topology, and not after that.
#[derive(Debug)]
struct StoppedOnce {
    body: Arc<dyn HeldBody>,
    stop: AtomicBool,
}

impl StoppedOnce {
    fn new(body: Arc<dyn HeldBody>) -> Arc<StoppedOnce> {
        Arc::new(StoppedOnce { body, stop: AtomicBool::new(true) })
    }
}

impl HeldBody for StoppedOnce {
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
        self.body.to_neutral()
    }

    fn counts(&self) -> Option<(usize, usize)> {
        self.body.counts()
    }

    fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
        if self.stop.swap(false, Ordering::Relaxed) {
            return Some(Err(BackendError::Cancelled("its topology".into())));
        }
        self.body.topology()
    }
}

/// A kernel that takes a body from its record, and is stopped giving the first one's topology.
#[derive(Debug, Default)]
struct RecordReader(AtomicU32);

impl HeldKernel for RecordReader {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn import(&self, exported: &Exported) -> Option<Result<Imported, BackendError>> {
        let nth = self.0.fetch_add(1, Ordering::Relaxed);
        let read = LoopbackKernel.import(exported)?;
        Some(read.map(|read| if nth == 0 { Imported { body: StoppedOnce::new(read.body), ..read } } else { read }))
    }
}

/// The stop may come after the kernel took the body, from the model or from the record, when it is
/// asked for the topology of what it read.
#[test]
fn a_hand_over_stopped_at_the_topology_is_tried_again() {
    let from_model = reader(|nth, read| Ok(if nth == 0 { HandedOver { body: StoppedOnce::new(read.body), ..read } } else { read }));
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
