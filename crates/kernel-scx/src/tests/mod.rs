#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod bodies;
mod booleans;
mod draft;
mod drawn;
mod histories;
mod neutral;
mod picks;
mod split;

use std::f64::consts::FRAC_1_SQRT_2;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cad_geom::det::DetMath as _;
use scx_boolean::{BooleanError, BooleanOp};
use scx_brep::Document;
use scx_num::error::ErrorKind;
use solidcraft_kernel_api::history::{Change, EdgeOrigin, FaceOrigin, generated};
use solidcraft_kernel_api::neutral::{BodyKind, EdgeCarrier, Model, SurfaceCarrier};
use solidcraft_kernel_api::op_values::SEAM_ANGLE;
use solidcraft_kernel_api::{
    BackendError, BoolOp, HandedOver, HeldBody, HeldKernel, HeldLoop, HeldShell, NeutralBody, Note, Place, PlaceOn, Primitive, StoredBody, Vec3,
    watch,
};

use crate::call::with_cx;
use crate::{NAME, RELEASE, ScxBody, ScxKernel, history, refusal, store, warned};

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

fn read(given: &NeutralBody) -> Result<HandedOver, BackendError> {
    ScxKernel.from_neutral(given).expect("scx reads the model")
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

fn combined(a: Primitive, b: Primitive, op: BoolOp) -> Result<Option<Arc<dyn HeldBody>>, BackendError> {
    ScxKernel.boolean(&*made(a), &*made(b), op).expect("scx takes it")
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

/// Only what scx itself says it doesn't do is called unsupported; a fault is called one, and what
/// SolidCraft doesn't ask of scx yet is not put on scx.
#[test]
fn a_refusal_says_whose_doing_it_is() {
    let of = |kind| refusal::sorted("round", kind, "why");
    assert_eq!(of(ErrorKind::Unsupported), BackendError::Unsupported("scx round: why".into()));
    assert_eq!(of(ErrorKind::Refused), BackendError::Invalid("scx round: why".into()));
    assert_eq!(of(ErrorKind::Cancelled), BackendError::Cancelled("round".into()));
    let fault = of(ErrorKind::Defect);
    assert_eq!(fault, refusal::fault("round", "why"));
    for (e, says) in
        [(fault, "a fault in the kernel"), (of(ErrorKind::Exhausted), "the most work"), (refusal::not_asked("round", "why"), "SolidCraft doesn't")]
    {
        assert!(matches!(&e, BackendError::Failed(why) if why.contains(says) && !why.contains("support")), "{e:?}");
    }
}
