//! A second kernel compiled in beside solidcore, for measurement: which operations go to it, and
//! the call that takes a body there and back as the record (`docs/design/kernel-layer.md` §3, §8).
//!
//! Only builds with the `backend-occt` feature have this module, and no build we ship turns it
//! on (`docs/kernel-support.md`). Without it the router is solidcore alone, and every call is
//! the call made before the router.
//!
//! With it, an operation goes to the other kernel when that kernel takes it
//! ([`solidcraft_kernel_api::Backend::supports`]). One it doesn't take runs on solidcore as it
//! would without the feature, and so does one it answers with [`BackendError::Unsupported`],
//! with [`BackendError::Exchange`] (a body it can't take, or a result it can't give back as a
//! record), or with any other failure but a stop: each is logged with its reason and counted
//! ([`fell_back`]), so a measurement sees it, and the user gets solidcore's result or words.
//!
//! `SOLIDCRAFT_KERNEL=solidcore` keeps every operation on solidcore in such a build, and
//! [`set_kernel`] changes the choice while the program runs, so one build can compare both.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use solidcraft_kernel_api::{Backend, BackendError, OpKind, Support};

use crate::body::Body;
use crate::{KernelError, Result};

/// Which kernel a build with another kernel compiled in sends the operations that kernel takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    /// Every operation on solidcore, as in a build without the feature.
    Solidcore,
    /// The operations Open CASCADE takes on Open CASCADE, the rest on solidcore.
    Occt,
}

impl Kernel {
    /// The kernel's name, as `SOLIDCRAFT_KERNEL` spells it.
    pub const fn name(self) -> &'static str {
        match self {
            Kernel::Solidcore => "solidcore",
            Kernel::Occt => "occt",
        }
    }
}

const UNREAD: u8 = 0;
const SOLIDCORE: u8 = 1;
const OCCT: u8 = 2;
// An explicit override can leave geometry from an earlier choice alive in the process.
const EXPLICIT_CHOICE: u8 = 4;

static CHOICE: AtomicU8 = AtomicU8::new(UNREAD);

static FELL_BACK: AtomicUsize = AtomicUsize::new(0);

/// How many operations so far went to solidcore although Open CASCADE was chosen (it doesn't
/// take the operation or an operand, or the body didn't cross): what a measurement counts as
/// unsupported.
pub fn fell_back() -> usize {
    FELL_BACK.load(Ordering::Relaxed)
}

/// The Open CASCADE build compiled in, as its adapter reports it.
pub fn occt_version() -> &'static str {
    crate::backend::Occt.version()
}

/// The kernel chosen: [`set_kernel`]'s, else `SOLIDCRAFT_KERNEL`'s, else Open CASCADE (the build
/// asked for it). An unknown name is logged and ignored.
pub fn kernel() -> Kernel {
    match CHOICE.load(Ordering::Relaxed) & !EXPLICIT_CHOICE {
        SOLIDCORE => Kernel::Solidcore,
        OCCT => Kernel::Occt,
        _ => {
            let chosen = match std::env::var("SOLIDCRAFT_KERNEL").ok().as_deref().map(str::trim) {
                Some("solidcore") => Kernel::Solidcore,
                None | Some("" | "occt") => Kernel::Occt,
                Some(other) => {
                    log::warn!("SOLIDCRAFT_KERNEL={other}: no such kernel in this build (solidcore, occt); using occt");
                    Kernel::Occt
                }
            };
            // A racing first read chooses the same, unless set_kernel came first: keep that.
            let _ = CHOICE.compare_exchange(UNREAD, code(chosen), Ordering::Relaxed, Ordering::Relaxed);
            kernel()
        }
    }
}

/// Chooses the kernel from now on, for every thread. Persistent geometry caches are
/// no longer trusted in this process: previously evaluated models may still be alive.
pub fn set_kernel(k: Kernel) {
    CHOICE.store(code(k) | EXPLICIT_CHOICE, Ordering::Relaxed);
}

/// The fixed process backend, if no experimental runtime override has been used.
pub(crate) fn cache_kernel() -> Option<Kernel> {
    let _ = kernel();
    match CHOICE.load(Ordering::Relaxed) {
        SOLIDCORE => Some(Kernel::Solidcore),
        OCCT => Some(Kernel::Occt),
        _ => None,
    }
}

/// Held by every test that chooses a kernel or counts [`fell_back`]: both are the process's, so
/// two such tests running at once would change each other's choice and count.
#[cfg(test)]
pub(crate) fn choosing() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const fn code(k: Kernel) -> u8 {
    match k {
        Kernel::Solidcore => SOLIDCORE,
        Kernel::Occt => OCCT,
    }
}

/// Primitive `p` made by Open CASCADE and named as solidcore names its own
/// ([`crate::adopt::named_primitive`]): `None` when it stays on solidcore (another kernel chosen,
/// or Open CASCADE's faces don't name as solidcore's do, logged).
pub fn primitive(p: &solidcraft_kernel_api::Primitive) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    let op = OpKind::of_primitive(p);
    let made = run(&crate::backend::Occt, op, &[], |k, _| k.primitive(p).map(Some))?;
    let named =
        made.and_then(|b| b.ok_or_else(|| KernelError::Failed("the primitive is empty".into()))).and_then(|b| crate::adopt::named_primitive(p, b));
    match named {
        Ok(b) => Some(Ok(b)),
        Err(e) => {
            log::warn!("{}: Open CASCADE's faces don't name as solidcore's do ({e}); solidcore runs it", op.name());
            None
        }
    }
}

/// `op` on `body` made by Open CASCADE (`run`), the body taken there as its record and the result
/// brought back: `None` when it stays on solidcore (another kernel chosen, or a body Open CASCADE
/// doesn't take, logged). An empty result is an error.
fn on_one(
    op: OpKind,
    body: &Body,
    run: impl FnOnce(
        &crate::backend::Occt,
        &<crate::backend::Occt as Backend>::Form,
    ) -> std::result::Result<<crate::backend::Occt as Backend>::Form, BackendError>,
) -> Option<Result<Body>> {
    let made = self::run(&crate::backend::Occt, op, &[body], |k, f| match f {
        [fb] => run(k, fb).map(Some),
        _ => Err(BackendError::Invalid(format!("{} takes one body", op.name()))),
    })?;
    Some(made.and_then(|b| b.ok_or_else(|| KernelError::Failed(format!("the {} is empty", op.name())))))
}

/// A fillet of `body`'s `edges` made by Open CASCADE ([`on_one`]).
pub fn fillet(body: &Body, edges: &[solidcore_record::Vec3], radius: f64) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::Fillet, body, |k, f| k.fillet(f, edges, radius, solidcraft_kernel_api::FilletTurn::Mitre))
}

/// A fillet of `body`'s `edges` made by Open CASCADE, with the picks whose edges are gone
/// ([`on_one`]).
pub fn fillet_removing(
    body: &Body,
    edges: &[solidcore_record::Vec3],
    radius: f64,
    turn: solidcraft_kernel_api::FilletTurn,
) -> Option<Result<(Body, Vec<solidcore_record::Vec3>)>> {
    use solidcraft_kernel_api::Modelling;
    let mut gone = Vec::new();
    let made = on_one(OpKind::Fillet, body, |k, f| {
        k.fillet_removing(f, edges, radius, turn).map(|(s, g)| {
            gone = g;
            s
        })
    })?;
    Some(made.map(|b| (b, gone)))
}

/// A fillet of each of `body`'s `edges` at its own radius made by Open CASCADE ([`on_one`]).
pub fn fillet_each(body: &Body, edges: &[solidcore_record::Vec3], radii: &[f64], turn: solidcraft_kernel_api::FilletTurn) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::Fillet, body, |k, f| k.fillet_each(f, edges, radii, turn))
}

/// A chamfer of `body`'s `edges` carrying a flat face on, made by Open CASCADE ([`on_one`]).
pub fn chamfer_carrying_face(body: &Body, edges: &[solidcore_record::Vec3], distance: f64) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::Chamfer, body, |k, f| k.chamfer_carrying_face(f, edges, distance))
}

/// An equal chamfer of `body`'s `edges` made by Open CASCADE ([`on_one`]).
pub fn chamfer(body: &Body, edges: &[solidcore_record::Vec3], distance: f64) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::Chamfer, body, |k, f| k.chamfer(f, edges, distance))
}

/// `body` hollowed to `thickness`, open at the faces nearest `open`, by Open CASCADE ([`on_one`]).
pub fn shell(body: &Body, open: &[solidcore_record::Vec3], thickness: f64) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::Shell, body, |k, f| k.shell(f, open, thickness))
}

/// A sheet thickened by Open CASCADE ([`on_one`]).
pub fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::Thicken, body, |k, f| k.thicken(f, thickness, symmetric))
}

/// The faces nearest `at` moved `distance` along their normals by Open CASCADE ([`on_one`]).
pub fn offset_faces(body: &Body, at: &[solidcore_record::Vec3], distance: f64) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::OffsetFaces, body, |k, f| k.offset_faces(f, at, distance))
}

/// The faces near `faces` drafted by Open CASCADE ([`on_one`]).
pub fn draft(
    body: &Body,
    faces: &[solidcore_record::Vec3],
    neutral: &solidcore_record::Plane,
    pull: solidcore_record::Vec3,
    angle: f64,
) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    on_one(OpKind::Draft, body, |k, f| k.draft(f, faces, neutral, pull, angle))
}

/// A body split by a plane by Open CASCADE, the pieces in solidcore's order ([`back_then_front`]):
/// `None` when it stays on solidcore (another kernel chosen, a tool that is not a plane, or pieces
/// Open CASCADE cannot give in that order, logged).
pub fn split_body(body: &Body, tool: &crate::SplitTool) -> Option<Result<Vec<Body>>> {
    use solidcraft_kernel_api::Modelling;
    let crate::SplitTool::Plane(plane) = tool else { return None };
    run_parts(
        &crate::backend::Occt,
        OpKind::Split,
        &[body],
        |k, f| match f {
            [fb] => k.split_body(fb, &solidcraft_kernel_api::SplitTool::Plane(*plane)),
            _ => Err(BackendError::Invalid("a split takes one body".into())),
        },
        |parts| back_then_front(plane, parts),
    )
}

/// Another kernel's pieces of a body split by `plane` in solidcore's order, the one on the
/// plane's back first: refused unless there is one piece on each side (solidcore's whole body
/// where the plane misses or nicks it, and its order of several pieces a side, are its own).
fn back_then_front(plane: &solidcore_record::Plane, parts: Vec<Body>) -> std::result::Result<Vec<Body>, BackendError> {
    use solidcraft_geom::PlaneGeom as _;
    let mut sided = Vec::with_capacity(parts.len());
    for part in parts {
        let at = crate::measure(&part).map_err(|e| BackendError::Exchange(format!("a piece can't be measured ({e})")))?.centroid;
        sided.push((plane.height(at), part));
    }
    match <[_; 2]>::try_from(sided) {
        Ok([(a, back), (b, front)]) if a < 0.0 && b > 0.0 => Ok(vec![back, front]),
        Ok([(a, front), (b, back)]) if a > 0.0 && b < 0.0 => Ok(vec![back, front]),
        Ok(_) => Err(BackendError::Unsupported("a split that leaves both pieces on one side".into())),
        Err(sided) => Err(BackendError::Unsupported(format!("a split into {} pieces", sided.len()))),
    }
}

/// A surface body trimmed by a plane by Open CASCADE ([`on_one`]); `None` for another tool or a
/// solid.
pub fn trim_keep(body: &Body, tool: &crate::SplitTool, keep: solidcraft_kernel_api::TrimKeep) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    let crate::SplitTool::Plane(plane) = tool else { return None };
    if !body.is_surface() {
        return None;
    }
    on_one(OpKind::Split, body, |k, f| k.trim_keep(f, &solidcraft_kernel_api::SplitTool::Plane(*plane), keep))
}

/// A loft through `sections` made by Open CASCADE and named as solidcore names its own: `None`
/// when it stays on solidcore (another kernel chosen, or sections it can't name, logged).
pub fn loft_with_rails(
    sections: &[(solidcore_record::Plane, solidcore_record::Loop2)],
    rails: &[Vec<solidcore_record::Vec3>],
    fit: crate::RailFit,
) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    let made = run_each(
        &crate::backend::Occt,
        OpKind::Loft,
        |k| k.loft(sections, rails, fit).map(|s| vec![s]),
        |bodies| {
            let (pieces, first) = crate::build::loft_plan(sections)?;
            bodies.into_iter().map(|b| crate::smlib_sweeps::name_loft(b, &pieces, first)).collect()
        },
    )?;
    Some(made.and_then(|mut b| b.pop().ok_or_else(|| KernelError::Failed("the loft is empty".into()))))
}

/// A loft from `lp` on `plane` to `apex` made by Open CASCADE and named as solidcore names its
/// own: `None` when it stays on solidcore (another kernel chosen, rails, or a loop it can't
/// name, logged).
pub fn loft_to_point_with_rails(
    plane: &solidcore_record::Plane,
    lp: &solidcore_record::Loop2,
    apex: solidcore_record::Vec3,
    rails: &[Vec<solidcore_record::Vec3>],
    fit: crate::RailFit,
) -> Option<Result<Body>> {
    use solidcraft_kernel_api::Modelling;
    if !rails.is_empty() {
        return None;
    }
    let made = run_each(
        &crate::backend::Occt,
        OpKind::Loft,
        |k| k.loft_to_point(plane, lp, apex, rails, fit).map(|s| vec![s]),
        |bodies| {
            let pieces = crate::helix::loft_to_point_plan(plane, lp, apex)?;
            bodies.into_iter().map(|b| crate::smlib_sweeps::name_loft_to_point(b, plane, &pieces)).collect()
        },
    )?;
    Some(made.and_then(|mut b| b.pop().ok_or_else(|| KernelError::Failed("the loft is empty".into()))))
}

/// The boolean of `a` and `b` made by Open CASCADE, the operands taken there as their records
/// and the result brought back: `None` when it stays on solidcore (another kernel chosen, or an
/// operand Open CASCADE doesn't take, logged).
pub fn boolean(a: &Body, b: &Body, op: solidcraft_kernel_api::BoolOp) -> Option<Result<Option<Body>>> {
    use solidcraft_kernel_api::Modelling;
    run(&crate::backend::Occt, OpKind::Boolean, &[a, b], |k, f| match f {
        [fa, fb] => k.boolean(fa, fb, op),
        _ => Err(BackendError::Invalid("a boolean takes two bodies".into())),
    })
}

/// `regions` on `plane` extruded from `start` to `end` by Open CASCADE, one body per region,
/// each named as solidcore names its own extrusion: `None` when it stays on solidcore (another
/// kernel chosen, or Open CASCADE's faces don't name as solidcore's do, logged).
pub fn extrude(
    plane: &solidcore_record::Plane,
    regions: &[solidcore_record::Region2],
    start: f64,
    end: f64,
    sides: solidcraft_kernel_api::ExtrudeSides<'_>,
) -> Option<Result<Vec<Body>>> {
    use solidcraft_kernel_api::{ExtrudeSides, Modelling};
    run_each(
        &crate::backend::Occt,
        OpKind::Extrude,
        |k| k.extrude(plane, regions, start, end, sides),
        |bodies| {
            let one_curve = match sides {
                ExtrudeSides::AsDrawn => None,
                ExtrudeSides::Whole(f) => Some(f),
            };
            let mut bodies = bodies.into_iter();
            crate::build::extrusion_plans(plane, regions, start, end, one_curve, |x| {
                let body = bodies.next().ok_or_else(|| KernelError::Failed("fewer solids than regions".into()))?;
                crate::smlib_sweeps::name_extrusion(body, plane, &x.pieces, Some(x.region), x.from, x.distance)
            })
        },
    )
}

/// `regions` on `plane` turned by `angle` about `axis` by Open CASCADE (`whole`: the whole
/// revolution's form at a full turn), one body per region, each named as solidcore names its own
/// revolution: `None` when it stays on solidcore (another kernel chosen, or Open CASCADE's faces
/// don't name as solidcore's do, logged).
pub fn revolve(
    plane: &solidcore_record::Plane,
    regions: &[solidcore_record::Region2],
    axis: solidcraft_kernel_api::Axis2,
    angle: f64,
    whole: bool,
    sides: solidcraft_kernel_api::RevolveSides<'_>,
) -> Option<Result<Vec<Body>>> {
    use solidcraft_kernel_api::{Modelling, RevolveSides};
    run_each(
        &crate::backend::Occt,
        OpKind::Revolve,
        |k| k.revolve(plane, regions, axis, angle, whole, sides),
        |bodies| {
            let one_curve = match sides {
                RevolveSides::JoinFreeForm(f) | RevolveSides::JoinArcsAndFreeForm(f) => Some(f),
                _ => None,
            };
            let plans = crate::build::revolution_plans_of(plane, regions, axis.origin, axis.dir, angle, one_curve)?;
            if plans.len() != bodies.len() {
                return Err(KernelError::Failed("not one solid per region".into()));
            }
            plans
                .iter()
                .zip(bodies)
                .map(|(x, body)| {
                    let (_, o, k, turn) = crate::smlib_sweeps::revolution_curves(plane, &x.pieces, x.origin, x.axis, x.angle)?;
                    let v = |a: [f64; 3]| solidcore_record::Vec3::new(a[0], a[1], a[2]);
                    crate::smlib_sweeps::name_revolution(body, plane, &x.pieces, v(o), v(k), turn)
                })
                .collect()
        },
    )
}

/// `run` on `backend`, with `operands` taken there as their records and the result brought back
/// as a body: `None` when the operation stays on solidcore (another kernel chosen, an operation
/// or an operand the backend doesn't take), else the backend's answer. `Ok(None)` is an empty
/// result, as for a cut that removes everything.
pub(crate) fn run<B: Backend>(
    backend: &B,
    op: OpKind,
    operands: &[&Body],
    run: impl FnOnce(&B, &[B::Form]) -> std::result::Result<Option<B::Form>, B::Error>,
) -> Option<Result<Option<Body>>> {
    if kernel() != Kernel::Occt {
        return None;
    }
    if backend.supports(op) == Support::No || operands.iter().any(|b| b.is_mesh()) {
        FELL_BACK.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let what = op.name();
    let answer = crate::guard(what, || {
        let forms = match import_all(backend, operands)? {
            Ok(forms) => forms,
            Err(e) => return Ok(Err(e)),
        };
        let made = match run(backend, &forms) {
            Ok(Some(form)) => form,
            Ok(None) => return Ok(Ok(None)),
            Err(e) => return Ok(Err(e.into())),
        };
        Ok(export_one(backend, &made, Some(operands))?.map(Some))
    });
    match answer {
        Ok(Ok(body)) => Some(Ok(body)),
        Ok(Err(BackendError::Unsupported(why))) => {
            log::debug!("{what}: {} doesn't take it ({why}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
        Ok(Err(BackendError::Exchange(why))) => {
            log::warn!("{what}: {} couldn't exchange the body ({why}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
        Ok(Err(BackendError::Cancelled(why))) => Some(Err(KernelError::from(BackendError::Cancelled(why)))),
        Ok(Err(e)) => {
            log::warn!("{what}: {} failed ({e}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
        Err(e) => {
            log::warn!("{what}: {} failed ({e}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

/// `run` on `backend` for an operation that takes no body and makes one body per profile region
/// (an extrusion, a revolution), each brought back as a body and handed with the rest to
/// `finish`, which names them as solidcore names its own: `None` when the operation stays on
/// solidcore (another kernel chosen, an operation the backend doesn't take, or `finish` can't
/// name what came back, which is logged with the reason), else the backend's answer.
pub(crate) fn run_each<B: Backend>(
    backend: &B,
    op: OpKind,
    run: impl FnOnce(&B) -> std::result::Result<Vec<B::Form>, B::Error>,
    finish: impl FnOnce(Vec<Body>) -> Result<Vec<Body>>,
) -> Option<Result<Vec<Body>>> {
    run_parts(
        backend,
        op,
        &[],
        |k, _| run(k),
        |bodies| finish(bodies).map_err(|e| BackendError::Exchange(format!("its faces don't name as solidcore's do ({e})"))),
    )
}

/// `run` on `backend` with `operands` taken there as their records, for an operation that makes
/// several bodies (a split's pieces), each brought back as a body and handed with the rest to
/// `finish`, which puts them in solidcore's order or says why it can't: `None` when the
/// operation stays on solidcore (another kernel chosen, an operation or an operand the backend
/// doesn't take, or `finish`'s refusal, each logged with the reason), else the backend's answer.
pub(crate) fn run_parts<B: Backend>(
    backend: &B,
    op: OpKind,
    operands: &[&Body],
    run: impl FnOnce(&B, &[B::Form]) -> std::result::Result<Vec<B::Form>, B::Error>,
    finish: impl FnOnce(Vec<Body>) -> std::result::Result<Vec<Body>, BackendError>,
) -> Option<Result<Vec<Body>>> {
    if kernel() != Kernel::Occt {
        return None;
    }
    if backend.supports(op) == Support::No || operands.iter().any(|b| b.is_mesh()) {
        FELL_BACK.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let what = op.name();
    let answer = crate::guard(what, || {
        let forms = match import_all(backend, operands)? {
            Ok(forms) => forms,
            Err(e) => return Ok(Err(e)),
        };
        let made = match run(backend, &forms) {
            Ok(made) => made,
            Err(e) => return Ok(Err(e.into())),
        };
        let mut bodies = Vec::with_capacity(made.len());
        for form in &made {
            // Each piece's order is `finish`'s to settle, so it is brought back without history.
            match export_one(backend, form, None)? {
                Ok(body) => bodies.push(body),
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(finish(bodies))
    });
    match answer {
        Ok(Ok(bodies)) => Some(Ok(bodies)),
        Ok(Err(BackendError::Unsupported(why))) => {
            log::info!("{what}: {} doesn't take it ({why}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
        Ok(Err(BackendError::Exchange(why))) => {
            log::warn!("{what}: {} couldn't give its result back ({why}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
        Ok(Err(BackendError::Cancelled(why))) => Some(Err(KernelError::from(BackendError::Cancelled(why)))),
        Ok(Err(e)) => {
            log::warn!("{what}: {} failed ({e}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
        Err(e) => {
            log::warn!("{what}: {} failed ({e}); solidcore runs it", B::ID);
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

/// `operands` as `backend`'s forms: handed over as exact bodies to a kernel that takes them
/// ([`Backend::takes_exact`]), else, and for a record no exact body holds (a face used on both
/// sides, wire edges), as their records.
fn import_all<B: Backend>(backend: &B, operands: &[&Body]) -> Result<std::result::Result<Vec<B::Form>, BackendError>> {
    let mut forms = Vec::with_capacity(operands.len());
    for b in operands {
        let exact = if backend.takes_exact() { crate::exact::exact_body(b).ok() } else { None };
        let form = match exact.and_then(|e| backend.import_exact(&e)) {
            Some(form) => form,
            None => backend.import(b.record()),
        };
        match form {
            Ok(form) => forms.push(form),
            Err(e) => return Ok(Err(e.into())),
        }
    }
    Ok(Ok(forms))
}

/// `form` brought back from `backend` as a body made from `operands`, with its history where the
/// backend gives one (none where `operands` is `None`): assembled from an exact body where the
/// backend gives one ([`Backend::export_exact`]), else read from its record.
fn export_one<B: Backend>(backend: &B, form: &B::Form, operands: Option<&[&Body]>) -> Result<std::result::Result<Body, BackendError>> {
    if let Some(exact) = backend.export_exact(form) {
        return match exact {
            Ok(mut exact) => {
                if operands.is_none() {
                    exact.history = None;
                }
                crate::exact::body_from_exact(exact, operands.unwrap_or_default()).map(Ok)
            }
            Err(e) => Ok(Err(e.into())),
        };
    }
    let out = match backend.export(form) {
        Ok(out) => out,
        Err(e) => return Ok(Err(e.into())),
    };
    let body = Body::from_record(out.record)?;
    Ok(Ok(match (out.history, operands) {
        (Some(h), Some(operands)) => body.with_history(h, operands)?,
        _ => body,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_can_change_while_the_program_runs() {
        let _chosen = choosing();
        set_kernel(Kernel::Solidcore);
        assert_eq!(kernel(), Kernel::Solidcore);
        assert!(cache_kernel().is_none());
        set_kernel(Kernel::Occt);
        assert_eq!(kernel(), Kernel::Occt);
        assert!(cache_kernel().is_none());
    }

    #[test]
    fn kernels_are_named_as_the_variable_spells_them() {
        assert_eq!(Kernel::Solidcore.name(), "solidcore");
        assert_eq!(Kernel::Occt.name(), "occt");
    }
}
