//! The solidcore backend: one kernel for the process (SMLib's context is process-global too),
//! every call under its lock and a panic guard.
//!
//! Upstream fixes ([`fixes`]) are solidcore's opt-in corrections of SMLib defects that the C++
//! fork fixed in its own sources; each one turned on here says which fork commit it matches.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use solidcore::kernel::{CancelToken, Kernel, KernelOptions, UpstreamFixes};

use crate::{Error, Result};

pub(crate) mod blend;
#[cfg(test)]
mod blend_tests;
pub(crate) mod boolean;
#[cfg(test)]
mod boolean_tests;
pub(crate) mod call;
mod convert;
#[cfg(test)]
mod convert_tests;
pub(crate) mod definition;
pub(crate) mod dump;
pub(crate) mod file;
pub(crate) mod history;
mod measure;
#[cfg(test)]
mod measure_tests;
pub(crate) mod merge;
#[cfg(test)]
mod merge_tests;
pub(crate) mod offset;
#[cfg(test)]
mod offset_tests;
pub(crate) mod picked;
pub(crate) mod split;
#[cfg(test)]
mod split_tests;
pub(crate) mod ssi;
pub(crate) mod sweep;
#[cfg(test)]
mod sweep_tests;
pub(crate) mod transform;
#[cfg(test)]
mod transform_tests;
pub(crate) mod trim;
#[cfg(test)]
mod trim_tests;

#[cfg(test)]
pub(crate) use convert::from_arrays;
pub(crate) use convert::{MAX_VALUE, from_arrays_with_shell_order, plane_placement, to_arrays, to_arrays_sampled_trims};
pub(crate) use measure::{
    area, bounds, check, check_local, check_owned, check_owned_scoped, check_scoped, classify_next, classify_point, classify_points,
    clearly_encloses_volume, curve_face_gap_bound, curve_face_side_gap_bound, edge_face_distance, face_flat_corners, has_trim_pole_at_middle,
    is_manifold_solid, mass_properties, solid_count,
};

/// A solidcore body: solidcore-ops' own, with its own lock (solidcore's operations take
/// `&mut Brep`, even to measure). The operation families that still call the kernel crate here
/// make one with `Body::from_kernel` and lock it with `Body::kernel`, a bridge solidcore-ops
/// keeps until the last family calls it instead (tangency-labs/solidcore#3304).
pub(crate) use solidcore_ops::Body;

/// The fixes this backend runs with: every one of solidcore's opt-in fixes of upstream SMLib
/// defects (`UpstreamFixes`, each naming its record and issue), whether or not the C++ fork has it.
/// A flag new to the solidcore pin is on without an edit here, and a retired flag drops out of
/// `UpstreamFixes::all` on its own. A fix that is broken is fixed or removed in solidcore, never
/// held off here.
pub(crate) fn fixes() -> UpstreamFixes {
    UpstreamFixes::all()
}

/// A new kernel, with this backend's fixes and the shared memos ([`start`] sets them).
fn fresh() -> Kernel {
    let mut k = Kernel::new(&KernelOptions::default());
    k.fixes = fixes();
    if let Some(m) = SHARED_MEMOS.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        k.share_memos(m);
    }
    k
}

/// The kernels calls run on. The lock is only held to take or put back a kernel, never during a
/// call: a call that runs long (or never returns) holds up nothing but its own body, so one
/// design's long operation never delays another's. Calls one after another all get the same
/// kernel; one that starts while another runs gets one of its own (solidcore keeps no global
/// state, and a body's identities are valid only in the kernel that issued them, so any kernel
/// takes any body).
///
/// A call stuck for good keeps its kernel and the thread it runs on, and costs nothing more: at
/// most `most_idle` kernels wait between calls, however many calls once ran side by side. A job
/// that starts again and sticks again holds one more each time, so at `most_running` calls a new
/// call fails, saying so, rather than grow without end or wait for calls that may never return.
pub(crate) struct Pool<K> {
    pub(crate) idle: Vec<K>,
    pub(crate) running: usize,
    pub(crate) most_idle: usize,
    pub(crate) most_running: usize,
}

impl<K> Pool<K> {
    /// A kernel for a call, the last used first; `None` when too many are running.
    pub(crate) fn take(&mut self, make: impl FnOnce() -> K) -> Option<K> {
        if self.running >= self.most_running {
            return None;
        }
        self.running += 1;
        Some(self.idle.pop().unwrap_or_else(make))
    }

    /// A call ended, handing back its kernel if it is fit to use again.
    pub(crate) fn put(&mut self, kernel: Option<K>) {
        self.running = self.running.saturating_sub(1);
        if let Some(kernel) = kernel
            && self.idle.len() < self.most_idle
        {
            self.idle.push(kernel);
        }
    }
}

/// Most calls at once. Far above what any work needs: an operation runs on at most 16 threads.
const MOST_RUNNING: usize = 256;

static POOL: Mutex<Pool<Kernel>> = Mutex::new(Pool { idle: Vec::new(), running: 0, most_idle: 8, most_running: MOST_RUNNING });

/// The memos every kernel of this pool shares with solidcore-ops' session's ([`start`] names
/// them there: `SharedMemos`, the blends recertified, the loop area signs certified and the
/// neighbourhoods a check found clean): what one kernel worked out serves the next, whatever
/// pool made it (a hit returns what working it out again returns, so sharing changes no
/// answer, only the work). A feature's operations run on this pool and the check of its
/// bodies on the session's, so without them the check met almost none of what the
/// operations and the checks before it had seen.
static SHARED_MEMOS: Mutex<Option<solidcore_ops::session::SharedMemos>> = Mutex::new(None);

/// Names this crate's fixes ([`fixes`]) to solidcore-ops' session, once: the kernels of its
/// calls then run with the fixes this crate's own kernels run with ([`fresh`]). A call the app
/// makes through solidcore-ops before this runs with them too: the workspace builds
/// solidcore-ops with its feature `all-fixes`.
pub(crate) fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let fixes = fixes();
        let on = fixes.flags().filter(|(_, on)| *on).map(|(name, _)| name);
        if let Err(e) = solidcore_ops::session::set_fixes(on) {
            log::warn!(target: "smlib", "solidcore-ops' session did not take the fixes: {e}");
        }
        // every kernel this backend's pool and solidcore-ops' session make shares one set of
        // memos: what one kernel worked out serves the next, whichever pool made it
        let memos = solidcore_ops::session::SharedMemos::default();
        *SHARED_MEMOS.lock().unwrap_or_else(PoisonError::into_inner) = Some(memos.clone());
        solidcore_ops::session::set_shared_memos(memos);
    });
}

fn take_kernel() -> Option<Kernel> {
    start();
    POOL.lock().unwrap_or_else(PoisonError::into_inner).take(fresh)
}

fn put_kernel(k: Option<Kernel>) {
    POOL.lock().unwrap_or_else(PoisonError::into_inner).put(k);
}

/// Every pooled kernel's profile (solidcore's `profile` feature), written as JSON Lines: the
/// scopes and counted work of its calls so far. A kernel mid-call is not in the pool; calls one
/// after another share one kernel, so sequential use is one tree.
#[cfg(feature = "solidcore-profile")]
pub(crate) fn write_kernel_profiles(w: &mut impl std::io::Write) -> std::io::Result<()> {
    for k in &POOL.lock().unwrap_or_else(PoisonError::into_inner).idle {
        k.take_profile().write_jsonl(w)?;
    }
    Ok(())
}

/// What a call must not find from the calls before it: the same operation on the same bodies
/// answers the same on any kernel, however much that kernel did first. (The stations it
/// remembers, and that a boolean is under way: one that failed part way leaves the context saying
/// so, and solves on a surface go by it. Marks, identities and what is only kept to reuse memory
/// change no answer, and a kernel holds no position in a random sequence: each sampling call draws
/// from the start of the seed's. The certificates it finished, kept by the exact content of their inputs
/// (`certificates`, the curve analyses), are the answers running them again gives, so they
/// stay. Tolerances and fixes are the same on every kernel.)
fn start_clean(k: &mut Kernel) {
    *k.blend_station_memo.borrow_mut() = Default::default();
    k.upstream_ub_passed.clear();
    k.context.set_doing_boolean(false);
}

/// A kernel kept out of use until dropped ([`crate::hold_a_kernel`]).
pub struct HeldKernel(Option<Kernel>);

impl Drop for HeldKernel {
    fn drop(&mut self) {
        put_kernel(self.0.take());
    }
}

pub(crate) fn hold_a_kernel() -> HeldKernel {
    HeldKernel(take_kernel())
}

/// Runs `f` on a kernel of its own. A panic in solidcore is caught: the kernel, which it may have
/// left half-updated, is dropped and the call fails with [`Error::Internal`]. A token over this
/// thread's work ([`crate::stop`]) stops it.
pub(crate) fn run<T: dump::Answer>(call: &'static str, f: impl FnOnce(&mut Kernel) -> std::result::Result<T, solidcore::SolidError>) -> Result<T> {
    run_on(call, &[], f)
}

thread_local! {
    /// How many solidcore calls this thread is inside: a panic now is caught ([`run_on`]).
    static IN_CALL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Is this thread inside a solidcore call, whose panic [`run_on`] or solidcore-ops' session
/// catches? (Crash reports mark such a panic recovered.)
pub(crate) fn in_call() -> bool {
    IN_CALL.with(std::cell::Cell::get) > 0 || solidcore_ops::session::in_call()
}

/// [`run`] for a call that reads the bodies `inputs`: should it fail while a dump folder is set,
/// they are left there ([`dump::failed`]).
pub(crate) fn run_on<T: dump::Answer>(
    call: &'static str,
    inputs: dump::Inputs<'_>,
    f: impl FnOnce(&mut Kernel) -> std::result::Result<T, solidcore::SolidError>,
) -> Result<T> {
    let stop = crate::stop::token();
    if stop.as_ref().is_some_and(CancelToken::is_cancelled) {
        return Err(Error::Cancelled(call));
    }
    call_on(call, inputs, stop, f)
}

/// [`run_on`], stopped by `stop`.
fn call_on<T: dump::Answer>(
    call: &'static str,
    inputs: dump::Inputs<'_>,
    stop: Option<CancelToken>,
    f: impl FnOnce(&mut Kernel) -> std::result::Result<T, solidcore::SolidError>,
) -> Result<T> {
    let Some(mut k) = take_kernel() else {
        log::warn!(target: "smlib", "{call}: refused, {MOST_RUNNING} kernel calls are still running");
        return Err(Error::Solidcore(format!("{call}: {MOST_RUNNING} kernel calls are still running")));
    };
    // Work on memos of its own (`solidcore_ops::session::with_memos_of_its_own`) runs on a new kernel
    // with those, as the session's calls do, and the pool's goes back to it unused below.
    let pooled = solidcore_ops::session::memos_of_its_own().map(|own| {
        let mut alone = fresh();
        alone.share_memos(&own);
        std::mem::replace(&mut k, alone)
    });
    start_clean(&mut k);
    k.cancel = stop.clone();
    // "Certify geometry" as this thread's work names it (`crate::certifying`)
    k.certify_geometry = solidcore_ops::session::certifies();
    // A profiler span per call: where the kernel's time goes.
    let _span = solidcraft_profile::span("solidcore", call);
    let in_flight = dump::in_flight(call);
    struct Depth;
    impl Drop for Depth {
        fn drop(&mut self) {
            IN_CALL.with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    IN_CALL.with(|d| d.set(d.get() + 1));
    let depth = Depth;
    let caught = catch_unwind(AssertUnwindSafe(|| f(&mut k)));
    drop(depth);
    let mut code = None;
    let r = match caught {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => {
            code = Some(e.failure_code(call));
            Err(Error::Solidcore(format!("{call}: {e}")))
        }
        Err(p) => {
            code = Some(crate::failure::FailureCode {
                call,
                kind: crate::failure::FailureCode::OPS,
                operation: "Internal",
                class: solidcore_ops::ErrorClass::Unclassed,
            });
            k = fresh();
            let why = p.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
            log::warn!(target: "smlib", "solidcore panicked in {call}: {why}");
            Err(Error::Internal(format!("{call}: {why}")))
        }
    };
    drop(in_flight);
    // Stopped, it is no failure to look into, and solidcore may have left the kernel part way.
    // No result either, even one solidcore finished first: the caller never has to ask whether
    // it came in time (as solidcore-ops' session answers).
    if stop.is_some_and(|s| s.is_cancelled()) {
        put_kernel(pooled);
        return match r {
            Err(Error::Internal(e)) => Err(Error::Internal(e)),
            _ => Err(Error::Cancelled(call)),
        };
    }
    if let (Some(code), Err(e)) = (code, &r) {
        crate::failure::failed(code, e);
    }
    let why = match &r {
        Ok(v) => v.refusal(),
        Err(e) => Some(e.to_string()),
    };
    if let Some(why) = why {
        // The kernel the call ran on, or the fresh one that replaced it after a panic.
        dump::failed(&k, call, &why, inputs);
    }
    k.cancel = None;
    put_kernel(Some(pooled.unwrap_or(k)));
    r
}

/// Use the same rule as solidcore-ops for a query that gives no answer.
/// [`solidcore_ops::error::is_no_answer`] keeps unported calls, cancellations and
/// exhausted blend certificates visible as errors even when another failure wraps them.
pub(crate) fn answer<T>(r: std::result::Result<T, solidcore::SolidError>) -> std::result::Result<Option<T>, solidcore::SolidError> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if solidcore_ops::error::is_no_answer(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Runs `f` on a kernel and `body`, its lock held for the call.
pub(crate) fn with_body<T: dump::Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &mut solidcore::topology::Brep) -> std::result::Result<T, solidcore::SolidError>,
) -> Result<T> {
    // A body a panic interrupted may be half-edited: it is never used again.
    if body.kernel_left_unfinished() {
        return Err(Error::Internal(format!("{call}: the body was left unfinished by an earlier panic")));
    }
    // No token stops it: stopped part way, solidcore may leave the body it borrows half-changed.
    call_on(call, &[("brep", body)], None, |k| f(k, &mut body.kernel()))
}

/// [`with_body`] on a body only this call reads (one the caller consumes): the token over this
/// thread's work stops it, since what a stopped call leaves half-changed is never read again.
pub(crate) fn with_own_body<T: dump::Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &mut solidcore::topology::Brep) -> std::result::Result<T, solidcore::SolidError>,
) -> Result<T> {
    if body.kernel_left_unfinished() {
        return Err(Error::Internal(format!("{call}: the body was left unfinished by an earlier panic")));
    }
    let stop = crate::stop::token();
    if stop.as_ref().is_some_and(CancelToken::is_cancelled) {
        return Err(Error::Cancelled(call));
    }
    call_on(call, &[("brep", body)], stop, |k| f(k, &mut body.kernel()))
}

/// An axis-aligned box from its lower corner, every edge length positive
/// ([`solidcore_ops::make_box`]).
pub(crate) fn make_box(origin: [f64; 3], size: [f64; 3]) -> Result<Body> {
    call::ops("create_box", || solidcore_ops::make_box(origin, size))
}

/// A cylinder about +Z from its base centre, radius and height positive
/// ([`solidcore_ops::make_cylinder`]).
pub(crate) fn make_cylinder(origin: [f64; 3], radius: f64, height: f64) -> Result<Body> {
    call::ops("create_cylinder", || solidcore_ops::make_cylinder(origin, radius, height))
}

/// A sheet of one face on the B-spline surface a control net gives
/// ([`solidcore_ops::net_sheet::sheet_from_net`]), taken as a body with the record's order: the
/// outer error is the call's (a cancel, a panic, the kernel failing while it builds the sheet or
/// reads it back as a body), the inner one the net's typed refusal.
#[allow(clippy::type_complexity)]
pub(crate) fn sheet_from_net(
    degree: [usize; 2],
    knots: Option<[Vec<f64>; 2]>,
    points: &[Vec<[f64; 3]>],
    weights: Option<&[Vec<f64>]>,
) -> Result<std::result::Result<(Body, solidcore_ops::net_sheet::NetSheet), solidcore_ops::net_sheet::NetSheetRefusal>> {
    use solidcore_ops::net_sheet::{NetSheetRefusal, sheet_from_net};
    call::ops("sheet_from_net", || {
        let (record, sheet) = match sheet_from_net(degree, knots, points, weights) {
            Ok(made) => made,
            // The kernel's own failure, a stop among them, is the call's, not a refusal of the net.
            Err(NetSheetRefusal::Failed(e)) => return Err(e),
            Err(why) => return Ok(Err(why)),
        };
        let (body, _) = Body::from_record(&record, true)?;
        Ok(Ok((body, sheet)))
    })
}

/// A sphere, radius positive ([`solidcore_ops::make_sphere`]).
pub(crate) fn make_sphere(center: [f64; 3], radius: f64) -> Result<Body> {
    call::ops("create_sphere", || solidcore_ops::make_sphere(center, radius))
}

/// A cone or frustum about +Z: base radius and height positive, top radius at least 0 and not
/// the base radius ([`solidcore_ops::make_cone`]).
pub(crate) fn make_cone(origin: [f64; 3], base_radius: f64, top_radius: f64, height: f64) -> Result<Body> {
    call::ops("create_cone", || solidcore_ops::make_cone(origin, base_radius, top_radius, height))
}

/// A ring torus about +Z, major radius > minor radius > 0 ([`solidcore_ops::make_torus`]).
pub(crate) fn make_torus(center: [f64; 3], major_radius: f64, minor_radius: f64) -> Result<Body> {
    call::ops("create_torus", || solidcore_ops::make_torus(center, major_radius, minor_radius))
}

/// The enclosed volume (`SmApiBrepComputeVolume`, [`Body::volume`]), its accuracy clamped as
/// [`mass_properties`] clamps it.
pub(crate) fn volume(body: &Body, relative_accuracy: f64) -> Result<f64> {
    let relative_accuracy = measure::accuracy(relative_accuracy)?;
    // A read on a body itself is not stopped by a cancelled token (as before with `with_body`).
    crate::stop::unstoppable(|| call::ops_on("brep_volume", &[("brep", body)], || body.volume(relative_accuracy)))
}

/// Face, edge and vertex counts ([`Body::counts`]).
pub(crate) fn counts(body: &Body) -> Result<[usize; 3]> {
    crate::stop::unstoppable(|| call::ops_on("counts", &[("brep", body)], || body.counts()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_upstream_fix_is_on() {
        let off: Vec<&str> = fixes().flags().filter(|(_, on)| !on).map(|(name, _)| name).collect();
        assert!(off.is_empty(), "UpstreamFixes flags are off: {off:?}");
    }

    #[test]
    fn a_box_measures_exactly() {
        let b = make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
        assert_eq!(counts(&b).unwrap(), [6, 12, 8]);
        let v = volume(&b, 1e-8).unwrap();
        assert!((v - 6000.0).abs() < 6000.0 * 1e-9, "{v}");
    }

    /// An accuracy finer than 1e-8 or not positive is 1e-8, as `mass_properties` takes it: a
    /// sphere's volume at 0, -1 and 1e-15 is its volume at 1e-8, on its closed form.
    #[test]
    fn a_volume_accuracy_out_of_range_is_clamped() {
        let ball = make_sphere([1.0, 2.0, 3.0], 5.0).unwrap();
        let at = volume(&ball, 1e-8).unwrap();
        assert!((at - 4.0 / 3.0 * std::f64::consts::PI * 125.0).abs() < 1e-6, "{at}");
        for acc in [0.0, -1.0, 1e-15] {
            assert_eq!(volume(&ball, acc).ok(), Some(at), "accuracy {acc}");
        }
    }

    #[test]
    fn hostile_numbers_are_refused() {
        assert!(make_box([f64::NAN, 0.0, 0.0], [1.0; 3]).is_err());
        assert!(make_box([0.0; 3], [1.0, -1.0, 1.0]).is_err());
        let b = make_box([0.0; 3], [1.0; 3]).unwrap();
        assert!(volume(&b, f64::INFINITY).is_err());
    }

    /// A boolean that fails part way leaves its kernel's context saying that one is under way. The
    /// next call on that kernel starts without it.
    #[test]
    fn a_boolean_that_failed_is_not_under_way_in_the_next_call() {
        for _ in 0..20 {
            let failed: Result<()> = run("fails", |k| {
                k.context.set_doing_boolean(true);
                let stopped = CancelToken::new();
                stopped.cancel();
                k.cancel = Some(stopped);
                k.check_cancelled("failed part way")
            });
            assert!(failed.is_err());
            assert!(run("next", |k| Ok(!k.context.doing_boolean())).unwrap());
        }
    }

    #[test]
    fn a_panic_is_an_error_and_the_kernel_is_fresh_after() {
        let r: Result<()> = run("test", |_| panic!("boom"));
        assert!(matches!(r, Err(Error::Internal(ref m)) if m.contains("boom")), "{r:?}");
        assert!(make_box([0.0; 3], [1.0; 3]).is_ok());
    }
}
