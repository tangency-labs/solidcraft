//! SMLib's check of a feature's bodies beside the features after it.
//!
//! Under [`kernel::Validation::EachFeature`] a feature ends with SMLib's full check of the bodies
//! it keeps, and the next feature used to wait for it: a third to a half of an evaluation went to
//! those checks, on one core. [`Checks`] detaches each check from the bodies it reads
//! ([`kernel::detach_kept`]) and runs it on a thread of its own while the evaluation goes on. What the features after it produce stands only once it passes: their
//! cache entries are held until then, and a refusal takes the evaluation back to the refused
//! feature, which then fails with the check's error and warnings, as it did when the check ran
//! in line. The results are the same either way; only the time differs.
//!
//! A window's evaluation does not wait for the checks still running when its last feature is
//! done ([`Pending`], `Model::set_background_checks`): the results show at once, and the checks
//! end beside the window. Their cache entries are held until then, a save keeps no model while
//! they run, and the next evaluation waits for them first. A refusal marks the refused feature and
//! every result after it stale and is carried into the next evaluation ([`Carried`]), which fails
//! that feature, on the same inputs, with the check's error and warnings, as the evaluation that
//! waited would have.
//!
//! A window shows the checks as one operation with how far they are ([`Pending::progress`]) and a
//! Cancel ([`Pending::cancel`]). A cancelled batch keeps nothing it found and holds no cache entry
//! for the results that waited on it: the next evaluation checks those features again.

use std::collections::{HashMap, VecDeque};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

use solidcraft_kernel as kernel;

use super::{CacheEntry, EvalCache, FeatureResult, KeptSlot, ModelBody, ModelState};

/// The evaluation's loop state just before a feature was evaluated: what a refusal of its check
/// puts back before evaluating it again.
#[derive(Default)]
pub(super) struct Saved {
    pub state: Arc<ModelState>,
    pub reserved: crate::ReservedBodyNames,
    pub out_len: usize,
    pub reuse: bool,
    pub prev_fp: u64,
    pub recomputed: usize,
    pub restored: usize,
    pub poses: HashMap<u64, u64>,
    pub component_keys: HashMap<u64, u64>,
    pub moved: Vec<(u64, Vec<ModelBody>)>,
    pub failed: HashMap<u64, (String, String)>,
    pub rolled_results: HashMap<u64, (u64, Option<u64>, FeatureResult)>,
    pub occurrence_transforms: Option<Vec<crate::Mat>>,
    pub stood: Option<std::collections::BTreeMap<u64, crate::Mat>>,
    pub joint_states: Option<Vec<(Vec<f64>, Vec<Option<String>>)>>,
    pub joints_dirty: bool,
    pub all_joints_resolved: bool,
    pub resolved_joints: std::collections::BTreeMap<u64, crate::CapturedJoint>,
}

/// How a feature whose check refused its bodies ends: as the check in line ended it.
#[derive(Clone)]
pub(super) struct Failure {
    pub error: kernel::KernelError,
    pub warning: Option<String>,
    pub import_report: Option<Arc<kernel::ImportReport>>,
    pub repair: Option<Arc<kernel::RepairReport>>,
    pub ms: f64,
}

/// A check that refused feature `index`'s bodies.
pub(super) struct Refused {
    pub index: usize,
    /// The refused feature and its cache key: the inputs its check refused.
    pub id: u64,
    pub key: u64,
    pub saved: Saved,
    pub failure: Failure,
}

struct Running {
    index: usize,
    id: u64,
    key: u64,
    saved: Saved,
    failure: Failure,
    done: std::thread::JoinHandle<kernel::Result<()>>,
}

/// What settling a batch of feature checks found.
pub(super) enum Settlement {
    /// The first check that refused its feature's bodies.
    Refused(Box<Refused>),
    /// The window cancelled the checks: what they found is not kept, and the features are
    /// checked again by the next evaluation.
    Cancelled { from: usize },
}

/// What a batch of checks ended with, as the model takes it: nothing wrong, a refusal to carry
/// into the next evaluation, or a cancel that makes those features be checked again.
#[derive(Clone)]
pub(super) enum Outcome {
    Passed,
    Refused(Box<Carried>),
    /// The second try of a refused feature ended ([`Pending::retry`]): what it made.
    Retried(Arc<super::Primed>),
    Cancelled {
        from: usize,
    },
}

/// A batch of checks' stop and progress, shared by the checks and the window's operations row.
struct CheckCancel {
    serial: u64,
    /// When the batch began: its row waits a second before it shows (so a short batch does not
    /// flash over the view after every edit).
    started: web_time::Instant,
    stop: kernel::Stop,
    /// The token of the checks started since the last refusal ([`CheckCancel::pass`]), which a
    /// refusal and the batch's stop both stop. The checks keep it alone, nested under no other,
    /// so every token over them reaches it directly.
    pass: Mutex<kernel::Stop>,
    done: AtomicUsize,
    total: AtomicUsize,
}

/// A new check batch's number, which names its row in the operations panel.
static NEXT_CHECK_RUN: AtomicU64 = AtomicU64::new(1);

impl CheckCancel {
    fn new() -> CheckCancel {
        CheckCancel {
            serial: NEXT_CHECK_RUN.fetch_add(1, Ordering::Relaxed),
            started: web_time::Instant::now(),
            stop: kernel::Stop::new(),
            pass: Mutex::new(kernel::Stop::new()),
            done: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
        }
    }

    /// A batch that began `age` ago: tests use one older than the row's threshold.
    fn started_ago(age: std::time::Duration) -> CheckCancel {
        CheckCancel { started: web_time::Instant::now() - age, ..CheckCancel::new() }
    }

    /// One feature's check started.
    fn check_started(&self) {
        self.total.fetch_add(1, Ordering::Relaxed);
    }

    /// One feature's check ended.
    fn finished(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    fn cancel(&self) {
        self.stop.stop();
        self.pass.lock().unwrap_or_else(|e| e.into_inner()).stop();
    }

    /// The token of the checks starting now: stopped by a refusal of a check before them
    /// ([`CheckCancel::refused`]) and by the batch's stop.
    fn pass(&self) -> kernel::Stop {
        self.pass.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A check refused: the checks started since the last refusal are stopped, and those started
    /// from now on take a new token (stopped at once if the batch already is).
    fn refused(&self) {
        let mut pass = self.pass.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::replace(&mut *pass, kernel::Stop::new()).stop();
        if self.cancelled() {
            pass.stop();
        }
    }

    fn cancelled(&self) -> bool {
        self.stop.is_stopped()
    }

    /// (run number, checks done, checks started, cancelling, how long the batch has run).
    fn progress(&self) -> (u64, usize, usize, bool, std::time::Duration) {
        let total = self.total.load(Ordering::Relaxed);
        (self.serial, self.done.load(Ordering::Relaxed).min(total), total, self.cancelled(), self.started.elapsed())
    }
}

/// Counts a check as done when its worker ends, whether it passed, refused, was stopped or
/// panicked. It is created only by the branch that runs the check, so it counts once.
struct Finished(Arc<CheckCancel>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.finished();
    }
}

pub(super) struct Checks {
    on: bool,
    /// Most checks running at once: the cores beside the evaluation's own.
    most: usize,
    running: VecDeque<Running>,
    /// Cache entries of features evaluated after a check that is still running, in order.
    held: Vec<(usize, CacheEntry)>,
    /// Features whose check refused their bodies, to fail again as it did.
    refused: HashMap<usize, Failure>,
    /// A refusal left to whoever settles the batch after the evaluation ([`Checks::settle`]).
    waiting: Option<Box<Refused>>,
    /// The batch's stop and progress, shared with the window once the evaluation returns.
    cancel: Arc<CheckCancel>,
    /// The check threads running beside the evaluation, against [`Checks::most`].
    threads: Threads,
}

/// The threads a batch's checks run on, counted against the batch's most ([`Checks::most`]).
/// Each feature check holds one while it runs ([`Checks::start`]). The check of a feature's
/// several bodies takes more only while some are free ([`super::run_kept`]), and while it holds
/// any, a feature check starts on a thread of its own only if one is free (it runs in line
/// otherwise). So whenever extra threads are held, the checks run on at most `most` threads.
/// Without them, the feature checks alone are bounded by [`Checks::settle`], as before.
#[derive(Clone)]
pub(super) struct Threads(Arc<(usize, Mutex<Taken>)>);

/// The threads held, and how many of them the checks of several bodies took.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Taken {
    all: usize,
    extra: usize,
}

/// Threads taken from [`Threads`], given back when dropped (also when a check panics, or its
/// thread could not start).
pub(super) struct Held {
    threads: Threads,
    count: usize,
    extra: bool,
}

impl Threads {
    pub fn new(most: usize) -> Threads {
        Threads(Arc::new((most, Mutex::new(Taken::default()))))
    }

    fn taken(&self) -> std::sync::MutexGuard<'_, Taken> {
        self.0.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Up to `want` threads beside a check's own, as many as are free (none once `most` are held).
    pub fn take(&self, want: usize) -> Held {
        let mut taken = self.taken();
        let count = want.min(self.0.0.saturating_sub(taken.all));
        taken.all += count;
        taken.extra += count;
        Held { threads: self.clone(), count, extra: true }
    }

    /// The thread of a feature check: `None` when every thread is held and the checks of several
    /// bodies hold some of them. While they hold none, the feature checks are bounded by
    /// [`Checks::settle`] alone, as before.
    fn hold(&self) -> Option<Held> {
        let mut taken = self.taken();
        if taken.all >= self.0.0 && taken.extra > 0 {
            return None;
        }
        taken.all += 1;
        Some(Held { threads: self.clone(), count: 1, extra: false })
    }

    /// (threads held, of them taken by the checks of several bodies).
    #[cfg(test)]
    fn held(&self) -> (usize, usize) {
        let taken = self.taken();
        (taken.all, taken.extra)
    }
}

impl Held {
    pub fn count(&self) -> usize {
        self.count
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut taken = self.threads.taken();
        taken.all = taken.all.saturating_sub(self.count);
        if self.extra {
            taken.extra = taken.extra.saturating_sub(self.count);
        }
    }
}

/// Most feature checks running beside the evaluation at once. Leaving one slot of SMLib's
/// 8-kernel pool for the evaluation thread prevents high-core machines from multiplying peak live
/// B-rep memory and thrashing the kernel pool by dropping warm `CheckMemo` instances.
const MAX_OVERLAP_CHECKS: usize = 7;

impl Checks {
    pub fn new(validation: kernel::Validation) -> Checks {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        #[cfg(test)]
        let cores = FORCED_CORES.get().unwrap_or(cores);
        let most = cores.saturating_sub(1).clamp(1, MAX_OVERLAP_CHECKS);
        Checks {
            on: validation == kernel::Validation::EachFeature && cores > 1,
            most,
            running: VecDeque::new(),
            held: Vec::new(),
            refused: HashMap::new(),
            waiting: None,
            cancel: Arc::new(CheckCancel::new()),
            threads: Threads::new(most),
        }
    }

    /// The batch's check threads, for the check of a feature's several bodies to take more from
    /// ([`super::run_kept`]).
    pub fn threads(&self) -> Threads {
        self.threads.clone()
    }

    /// The checks run beside the evaluation ([`Checks::detach`] detaches them), not in line.
    pub fn detaches(&self) -> bool {
        self.on
    }

    /// The check of the bodies `after` adds to `before`, detached from them so it can run beside
    /// the features after it ([`kernel::detach_kept`]); `None` when it runs in line.
    pub fn detach(&self, before: &ModelState, after: &ModelState) -> Option<Vec<(String, kernel::KeptCheck)>> {
        // The detached checks keep this token, so the window's Cancel and a refusal of a check
        // before them stop them too (and the evaluation's own token still does). One token, not
        // two nested: a token made between them would go with this scope, and with it the link.
        self.on.then(|| {
            self.cancel.pass().within(|| {
                let prior = super::ShapeIndex::new(&before.bodies);
                after
                    .bodies
                    .iter()
                    .filter(|b| !prior.contains(&b.body))
                    .filter(|b| {
                        let reused = super::checked_thread_output(&b.body);
                        #[cfg(test)]
                        if reused {
                            super::cost_tests::count(|c| c.reused_checks += 1);
                        }
                        !reused
                    })
                    .map(|b| {
                        #[cfg(test)]
                        super::cost_tests::count(|c| c.detached_checks += 1);
                        (b.name.clone(), kernel::detach_kept(&b.body))
                    })
                    .collect()
            })
        })
    }

    /// The failure feature `index` ends with, when its check refused it before.
    /// Whether feature `index`'s check refused its bodies, leaving the failure in place.
    pub fn refused_at(&self, index: usize) -> Option<&Failure> {
        self.refused.get(&index)
    }

    pub fn refused(&mut self, index: usize) -> Option<Failure> {
        self.refused.remove(&index)
    }

    /// Runs `check`, feature `index`'s check, on a thread of its own. `Err`: no thread could
    /// start, and this is the check's own result, made here.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        index: usize,
        id: u64,
        key: u64,
        saved: Saved,
        failure: Failure,
        check: impl FnOnce() -> kernel::Result<()> + Send + 'static,
    ) -> kernel::Result<()> {
        #[cfg(test)]
        let check = {
            let forced = refused_for_test();
            move || forced.and_then(|()| check())
        };
        // Built on bodies a check refused: it does not stand, whatever its own check would say.
        if self.waiting.is_some() {
            return Ok(());
        }
        self.cancel.check_started();
        // The thread the check runs on, held until it ends (or given back if it cannot start).
        // None is free while the checks of several bodies hold the rest: it runs here, as when
        // its thread cannot start.
        let Some(hold) = self.threads.hold() else {
            let _finished = Finished(self.cancel.clone());
            return self.cancel.stop.within(check);
        };
        // Taken by whichever runs it: the thread, or this one when the thread cannot start.
        let shared = Arc::new(Mutex::new(Some(check)));
        let taken = shared.clone();
        let (stop, pass) = (self.cancel.stop.clone(), self.cancel.pass());
        let finished = self.cancel.clone();
        // The worker does not inherit this thread's rigor, and a kernel outside `with_rigor`
        // certifies. A fast feature's deferred check has to stay fast.
        let rigor = kernel::rigor::rigor();
        let started = kernel::kernel_thread("feature-check").spawn(kernel::held_kernel::carrying(move || {
            let _hold = hold;
            kernel::with_rigor(rigor, || {
                stop.within(|| {
                    pass.within(|| match taken.lock().ok().and_then(|mut c| c.take()) {
                        Some(check) => {
                            let _finished = Finished(finished.clone());
                            check()
                        }
                        None => Ok(()),
                    })
                })
            })
        }));
        match started {
            Ok(done) => {
                self.running.push_back(Running { index, id, key, saved, failure, done });
                Ok(())
            }
            Err(_) => self.cancel.stop.within(|| match shared.lock().ok().and_then(|mut c| c.take()) {
                Some(check) => {
                    let _finished = Finished(self.cancel.clone());
                    check()
                }
                None => Ok(()),
            }),
        }
    }

    /// Stores the cache entry of feature `index` once no check before it, or of it, is running.
    pub fn store(&mut self, index: usize, entry: CacheEntry, cache: &Mutex<EvalCache>, kept: &KeptSlot) {
        // Nothing from a refused feature on is kept.
        if self.waiting.as_ref().is_some_and(|r| r.index <= index) {
            return;
        }
        if self.running.front().is_some_and(|r| r.index <= index) {
            self.held.push((index, entry));
        } else {
            entry.put(cache, kept);
        }
    }

    /// Takes the checks that ended (all of them with `wait`, or while too many run), in order:
    /// the first that refused, with what it puts back. Cache entries are stored as the checks
    /// before them pass. With `hold`, a refusal is not given but kept for the first call without
    /// it: a window's evaluation leaves it to be tried again beside the window
    /// ([`super::Model::retry_beside`]).
    pub fn settle(&mut self, wait: bool, hold: bool, cache: &Mutex<EvalCache>, kept: &KeptSlot) -> Option<Settlement> {
        // Cancelled: wait for the checks to notice (when the caller waits, or once they have all
        // ended), drop what they held, and tell the model to check those features again.
        if self.cancel.cancelled() {
            if !(wait || self.ended()) {
                return None;
            }
            let from = self.waiting.take().map(|r| r.index).or(self.running.front().map(|r| r.index)).unwrap_or(0);
            while let Some(r) = self.running.pop_front() {
                let _ = r.done.join();
            }
            self.held.clear();
            return Some(Settlement::Cancelled { from });
        }
        if self.waiting.is_some() {
            return if hold { None } else { self.waiting.take().map(Settlement::Refused) };
        }
        while let Some(front) = self.running.front() {
            if !(wait || self.running.len() > self.most || front.done.is_finished()) {
                break;
            }
            let Some(r) = self.running.pop_front() else { break };
            let passed = match r.done.join() {
                Ok(check) => check,
                Err(_) => Err(kernel::KernelError::Internal(format!("{}: the check's thread stopped", r.index))),
            };
            // A cancel that arrived while the check was being joined: it wins over a refusal.
            if self.cancel.cancelled() {
                self.running.clear();
                self.held.clear();
                return Some(Settlement::Cancelled { from: r.index });
            }
            if let Err(error) = passed {
                // What came after it was evaluated on bodies the check refuses: none of it stands.
                // The checks still running, all of features after it, are dropped unjoined and
                // stopped; the checks started from here on take a new token.
                self.cancel.refused();
                self.running.clear();
                self.held.retain(|(i, _)| *i < r.index);
                let refused = Box::new(Refused { index: r.index, id: r.id, key: r.key, saved: r.saved, failure: Failure { error, ..r.failure } });
                if hold {
                    self.waiting = Some(refused);
                    return None;
                }
                return Some(Settlement::Refused(refused));
            }
            let upto = self.running.front().map_or(usize::MAX, |next| next.index);
            for (i, entry) in std::mem::take(&mut self.held) {
                if i < upto {
                    entry.put(cache, kept);
                } else {
                    self.held.push((i, entry));
                }
            }
        }
        None
    }

    /// A batch of one check that waits until the returned function runs, or the batch is
    /// cancelled: for callers' tests of what happens while feature checks are under way.
    #[doc(hidden)]
    pub fn running_for_tests(age: std::time::Duration) -> (Checks, impl FnOnce() + Send) {
        let mut checks = Checks::new(kernel::Validation::EachFeature);
        checks.on = true;
        checks.cancel = Arc::new(CheckCancel::started_ago(age));
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let end = move || {
            let _ = tx.send(());
        };
        let stop = checks.cancel.stop.clone();
        let _ = checks.start(
            0,
            0,
            0,
            Saved::default(),
            Failure { error: kernel::KernelError::Failed("test check".into()), warning: None, import_report: None, repair: None, ms: 0.0 },
            move || loop {
                if stop.is_stopped() {
                    return Err(kernel::KernelError::Failed("the check was stopped".into()));
                }
                match rx.recv_timeout(std::time::Duration::from_millis(5)) {
                    Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            },
        );
        (checks, end)
    }

    /// Feature `index`'s check refused its bodies: it ends with `failure` when evaluated again.
    pub fn refuse(&mut self, index: usize, failure: Failure) {
        self.refused.insert(index, failure);
    }

    /// A check is still running, or refused a feature and is not settled yet.
    pub fn running(&self) -> bool {
        !self.running.is_empty() || self.waiting.is_some()
    }

    /// Every check started has ended (its thread is done): settling them waits for nothing.
    fn ended(&self) -> bool {
        self.running.iter().all(|r| r.done.is_finished())
    }
}

#[cfg(test)]
thread_local! {
    /// For tests: the cores [`Checks::new`] counts on this thread.
    static FORCED_CORES: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// For tests: the rigors at which this thread's feature checks refuse whatever they check.
    static REFUSED_AT: std::cell::Cell<&'static [kernel::rigor::Rigor]> = const { std::cell::Cell::new(&[]) };
}

/// For tests: `f` with the feature checks of this thread's evaluations detached (`cores` over 1)
/// or in line (1) whatever the machine has, and every check of bodies built at one of the rigors
/// `refused` refusing them.
#[cfg(test)]
pub(super) fn with_checks_refused<R>(cores: usize, refused: &'static [kernel::rigor::Rigor], f: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>, &'static [kernel::rigor::Rigor]);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORCED_CORES.set(self.0);
            REFUSED_AT.set(self.1);
        }
    }
    let _restore = Restore(FORCED_CORES.replace(Some(cores)), REFUSED_AT.replace(refused));
    f()
}

/// The refusal [`with_checks_refused`] asks of a check made now, on the evaluation's thread.
#[cfg(test)]
pub(super) fn refused_for_test() -> kernel::Result<()> {
    if REFUSED_AT.get().contains(&kernel::rigor::rigor()) { Err(kernel::KernelError::Failed("refused for a test".into())) } else { Ok(()) }
}

/// A check refusal an evaluation that did not wait for its checks left to the next one: the
/// feature `id` on the inputs of cache key `key` ends with `failure`.
#[derive(Clone)]
pub(super) struct Carried {
    pub id: u64,
    pub key: u64,
    pub failure: Failure,
}

impl std::fmt::Debug for Carried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Carried {{ id: {}, key: {:x}, error: {} }}", self.id, self.key, self.failure.error)
    }
}

/// The checks an evaluation left running when it returned ([`Checks::running`]), shared by the
/// model and its copies: whichever settles them first stores the cache entries that waited for
/// them, and each takes the same outcome.
pub(super) struct Pending {
    state: Mutex<PendingState>,
    /// Woken when the settling ends ([`PendingState::Settling`]).
    settled: std::sync::Condvar,
    /// The second try of a refused feature ([`Pending::retry`]), not a batch of checks.
    retry: bool,
    /// The batch's stop and progress, reachable while `Checks` is being settled outside the lock.
    cancel: Arc<CheckCancel>,
}

enum PendingState {
    Running(Checks),
    /// A caller is settling them, outside the lock (it waits for checks still running).
    Settling,
    /// Every check ended: what they found.
    Ended(Outcome),
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pending")
    }
}

impl Pending {
    pub fn new(checks: Checks) -> Arc<Pending> {
        let cancel = checks.cancel.clone();
        Arc::new(Pending { state: Mutex::new(PendingState::Running(checks)), settled: std::sync::Condvar::new(), retry: false, cancel })
    }

    /// The second try of a feature its check refused, `made` on a thread of its own: it runs, is
    /// cancelled and is settled as a batch of one check. Cancelled, it leaves the results from
    /// `from` on to be evaluated again. `None` when no thread could start.
    pub fn retry(from: usize, made: impl FnOnce() -> super::Primed + Send + 'static) -> Option<Arc<Pending>> {
        let cancel = Arc::new(CheckCancel::new());
        cancel.check_started();
        let pending =
            Arc::new(Pending { state: Mutex::new(PendingState::Settling), settled: std::sync::Condvar::new(), retry: true, cancel: cancel.clone() });
        let ended = pending.clone();
        kernel::kernel_thread("feature-retry")
            .spawn(kernel::held_kernel::carrying(move || {
                let made = kernel::guard("the second try", || Ok(cancel.stop.within(made)));
                cancel.finished();
                let outcome = match made {
                    Ok(made) if !cancel.cancelled() => Outcome::Retried(Arc::new(made)),
                    _ => Outcome::Cancelled { from },
                };
                *ended.state.lock().unwrap_or_else(|e| e.into_inner()) = PendingState::Ended(outcome);
                ended.settled.notify_all();
            }))
            .ok()?;
        Some(pending)
    }

    /// This is a second try ([`Pending::retry`]) that has not ended.
    pub fn retrying(&self) -> bool {
        self.retry && !matches!(&*self.state.lock().unwrap_or_else(|e| e.into_inner()), PendingState::Ended(_))
    }

    /// (run number, checks done, checks started, cancelling, how long the batch has run), or
    /// `None` once the batch ended (its outcome is taken by [`Pending::outcome`]).
    pub fn progress(&self) -> Option<(u64, usize, usize, bool, std::time::Duration)> {
        match &*self.state.lock().unwrap_or_else(|e| e.into_inner()) {
            PendingState::Ended(_) => None,
            PendingState::Running(_) | PendingState::Settling => Some(self.cancel.progress()),
        }
    }

    /// Stop the batch at its next check: what it found is not kept, and the model checks those
    /// features again by the next evaluation.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.cancelled()
    }

    /// Once every check has ended (waiting for them with `wait`): `Some` of the first refusal, if
    /// one refused. `None` while a check runs and `wait` is false. The cache entries held for the
    /// checks go into `cache` as the checks before them pass, as [`Checks::settle`] stores them.
    ///
    /// The lock is never held while a check is waited for: the caller that settles takes the
    /// checks out and settles them outside it. Meanwhile a caller that does not wait is answered
    /// at once (`None`), and one that waits waits for that settling to end, then takes its
    /// outcome.
    pub fn outcome(&self, wait: bool, cache: &Mutex<EvalCache>, kept: &KeptSlot) -> Option<Outcome> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let settling = match &*state {
                PendingState::Ended(outcome) => return Some(outcome.clone()),
                PendingState::Settling => {
                    if !wait {
                        return None;
                    }
                    true
                }
                PendingState::Running(checks) => {
                    if !(wait || checks.ended()) {
                        return None;
                    }
                    false
                }
            };
            if settling {
                state = self.settled.wait(state).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            let PendingState::Running(mut checks) = std::mem::replace(&mut *state, PendingState::Settling) else {
                return None;
            };
            drop(state);
            let outcome = match checks.settle(true, false, cache, kept) {
                Some(Settlement::Refused(r)) => {
                    let r = *r;
                    Outcome::Refused(Box::new(Carried { id: r.id, key: r.key, failure: r.failure }))
                }
                Some(Settlement::Cancelled { from }) => Outcome::Cancelled { from },
                None => Outcome::Passed,
            };
            let mut done = self.state.lock().unwrap_or_else(|e| e.into_inner());
            *done = PendingState::Ended(outcome.clone());
            self.settled.notify_all();
            return Some(outcome);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::CachedEval;
    use super::*;
    use kernel::KernelError;

    fn saved() -> Saved {
        Saved {
            state: Arc::new(ModelState::default()),
            reserved: Default::default(),
            out_len: 0,
            reuse: false,
            prev_fp: 0,
            recomputed: 0,
            restored: 0,
            poses: HashMap::new(),
            component_keys: HashMap::new(),
            moved: Vec::new(),
            failed: HashMap::new(),
            rolled_results: HashMap::new(),
            occurrence_transforms: None,
            stood: None,
            joint_states: None,
            joints_dirty: false,
            all_joints_resolved: true,
            resolved_joints: Default::default(),
        }
    }

    fn failure() -> Failure {
        Failure { error: KernelError::Failed(String::new()), warning: Some("kept".into()), import_report: None, repair: None, ms: 1.0 }
    }

    fn entry(key: u64) -> CacheEntry {
        let whole = CachedEval {
            error: None,
            error_code: None,
            failed_itself: false,
            warning: None,
            import_report: None,
            repair: None,
            lost_projections: None,
            refused_faces: None,
            tries_cut: false,
            ms: 0.0,
            state: Arc::new(ModelState::default()),
            unchecked: None,
            results: None,
        };
        CacheEntry { key, feature: 0, whole, bytes: 1, cache_whole: true, change: None }
    }

    fn checks() -> Checks {
        Checks {
            on: true,
            most: 4,
            running: VecDeque::new(),
            held: Vec::new(),
            refused: HashMap::new(),
            waiting: None,
            cancel: Arc::new(CheckCancel::new()),
            threads: Threads::new(4),
        }
    }

    /// Only an exact checked shape is excluded before detaching can copy its native form.
    #[test]
    fn checked_thread_outputs_are_excluded_before_the_native_check_is_detached() {
        use super::super::{EvalValidationGuard, cost_tests, remember_checked_thread_output};
        let body = kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let equal_geometry = kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let after = ModelState {
            bodies: vec![ModelBody::new("Checked".into(), body.clone(), 1), ModelBody::new("Other".into(), equal_geometry, 1)],
            ..ModelState::default()
        };
        let _scope = EvalValidationGuard::new(kernel::Validation::EachFeature);
        kernel::check_kept(&body).unwrap();
        remember_checked_thread_output("Checked", &body);
        let mut detached = None;
        let work = cost_tests::counted(|| detached = checks().detach(&ModelState::default(), &after));
        let detached = detached.unwrap();
        assert_eq!(work.detached_checks, 1, "only the other native shape is detached");
        assert_eq!(work.reused_checks, 1);
        assert_eq!(detached.len(), 1);
        assert_eq!(detached[0].0, "Other");
        assert!(super::super::run_kept(detached, Vec::new(), &Threads::new(0)).is_ok(), "the other result still runs its full check");
    }

    /// Keeping a body's name cannot validate a later output that has another shape record.
    #[test]
    fn a_changed_thread_output_still_detaches_its_final_check() {
        use super::super::{EvalValidationGuard, cost_tests, remember_checked_thread_output};
        let body = kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let changed = kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(3.0, 2.0, 2.0)).unwrap();
        let after = ModelState { bodies: vec![ModelBody::new("Part".into(), changed, 1)], ..ModelState::default() };
        let _scope = EvalValidationGuard::new(kernel::Validation::EachFeature);
        kernel::check_kept(&body).unwrap();
        remember_checked_thread_output("Part", &body);
        let mut detached = None;
        let work = cost_tests::counted(|| detached = checks().detach(&ModelState::default(), &after));
        assert_eq!(work.detached_checks, 1);
        assert_eq!(work.reused_checks, 0);
        assert!(super::super::run_kept(detached.unwrap(), Vec::new(), &Threads::new(0)).is_ok());
    }

    /// A check that ends after the evaluation went on, with `r`.
    fn later(r: kernel::Result<()>) -> impl FnOnce() -> kernel::Result<()> + Send + 'static {
        move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            r
        }
    }

    /// Feature 1's check refuses its bodies while feature 0's passes: feature 0's result is
    /// stored, the results of features 1 and 2 (evaluated on the refused bodies) are not, and
    /// feature 1 ends with the check's error and the warnings it had.
    #[test]
    fn a_refused_check_takes_back_what_came_after_it() {
        let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
        let mut c = checks();
        assert!(c.start(0, 100, 10, saved(), failure(), later(Ok(()))).is_ok());
        c.store(0, entry(10), &cache, &kept);
        assert!(c.start(1, 101, 11, saved(), failure(), later(Err(KernelError::Failed("refused".into())))).is_ok());
        c.store(1, entry(11), &cache, &kept);
        c.store(2, entry(12), &cache, &kept);
        assert!(cache.lock().unwrap().is_empty(), "held while the checks run");
        let Settlement::Refused(refused) = c.settle(true, false, &cache, &kept).expect("the second check refuses") else {
            panic!("the second check refuses")
        };
        let refused = *refused;
        assert_eq!(refused.index, 1);
        assert_eq!(refused.failure.error, KernelError::Failed("refused".into()));
        assert_eq!(refused.failure.warning.as_deref(), Some("kept"));
        {
            let m = cache.lock().unwrap();
            assert!(m.states.map.contains_key(&10) && !m.states.map.contains_key(&11) && !m.states.map.contains_key(&12));
        }
        c.refuse(1, refused.failure);
        assert!(c.refused(1).is_some() && c.refused(1).is_none());
        assert!(c.settle(true, false, &cache, &kept).is_none());
    }

    /// The batch counts the checks started and ended, for the operations panel's row.
    #[test]
    fn progress_counts_started_and_finished_checks() {
        let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
        let mut c = checks();
        let (serial, done, total, cancelling, _) = c.cancel.progress();
        assert!(serial > 0);
        assert_eq!((done, total, cancelling), (0, 0, false));
        assert!(c.start(0, 100, 10, saved(), failure(), later(Ok(()))).is_ok());
        assert!(c.start(1, 101, 11, saved(), failure(), later(Ok(()))).is_ok());
        let (_, done, total, cancelling, _) = c.cancel.progress();
        assert_eq!((done, total, cancelling), (0, 2, false), "started, not ended");
        assert!(c.settle(true, false, &cache, &kept).is_none());
        let (_, done, total, cancelling, _) = c.cancel.progress();
        assert_eq!((done, total, cancelling), (2, 2, false));
    }

    /// A cancelled batch is not a refusal: it stops the checks, drops what they held for the
    /// features after them, and says from which feature the results are to be checked again.
    #[test]
    fn a_cancelled_batch_is_not_a_refusal_and_drops_held_results() {
        let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
        let mut c = checks();
        let stop = c.cancel.stop.clone();
        assert!(
            c.start(0, 100, 10, saved(), failure(), move || {
                while !stop.is_stopped() {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(KernelError::Failed("the check was stopped".into()))
            })
            .is_ok()
        );
        c.store(0, entry(10), &cache, &kept);
        assert!(c.running());
        assert_eq!((c.cancel.progress().1, c.cancel.progress().2, c.cancel.progress().3), (0, 1, false));
        c.cancel.cancel();
        assert!(c.cancel.cancelled(), "the row says it is stopping");
        let Settlement::Cancelled { from } = c.settle(true, false, &cache, &kept).expect("cancelled") else { panic!("cancelled") };
        assert_eq!(from, 0);
        assert!(cache.lock().unwrap().is_empty(), "the held result is dropped, to be checked again");
        assert!(!c.running());
        assert_eq!((c.cancel.progress().1, c.cancel.progress().2), (1, 1));
    }

    /// Checks an evaluation left running ([`Pending`]): nothing is settled while they run unless
    /// asked to wait; then the results held for them are stored as the checks before them pass,
    /// and the first refusal is the outcome, naming its feature and the inputs it refused, for
    /// every model sharing them.
    #[test]
    fn checks_left_running_settle_once_with_the_first_refusal() {
        let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
        let mut c = checks();
        let slow = |r: kernel::Result<()>| {
            move || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                r
            }
        };
        assert!(c.start(0, 100, 10, saved(), failure(), slow(Ok(()))).is_ok());
        c.store(0, entry(10), &cache, &kept);
        assert!(c.start(1, 101, 11, saved(), failure(), slow(Err(KernelError::Failed("refused".into())))).is_ok());
        c.store(1, entry(11), &cache, &kept);
        c.store(2, entry(12), &cache, &kept);
        assert!(c.running());
        let pending = Pending::new(c);
        assert!(pending.outcome(false, &cache, &kept).is_none(), "still running: nothing settled");
        assert!(cache.lock().unwrap().is_empty());
        let Outcome::Refused(refused) = pending.outcome(true, &cache, &kept).expect("ended") else { panic!("the second check refuses") };
        assert_eq!((refused.id, refused.key), (101, 11));
        assert_eq!(refused.failure.error, KernelError::Failed("refused".into()));
        assert_eq!(refused.failure.warning.as_deref(), Some("kept"));
        {
            let m = cache.lock().unwrap();
            assert!(m.states.map.contains_key(&10) && !m.states.map.contains_key(&11) && !m.states.map.contains_key(&12));
        }
        // A copy sharing them takes the same outcome.
        let Outcome::Refused(again) = pending.outcome(false, &cache, &kept).expect("ended") else { panic!("refused") };
        assert_eq!((again.id, again.key), (101, 11));
    }

    /// A design whose join SMLib's check refuses: a box joined to an imported block with one
    /// edge off its face (the block already fails the check).
    fn refused_join() -> crate::Document {
        let mut doc = crate::Document::new("refused join");
        let step: Arc<str> = std::fs::read_to_string(solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH).unwrap().into();
        let kind =
            crate::FeatureKind::Import { file: "block.step".into(), step, components: Vec::new(), skip: Vec::new(), records: None, body_index: None };
        doc.add_feature(kind, Some("Block")).unwrap();
        doc
    }

    /// What an evaluation leaves to compare by: each feature's id, error and warning, and the
    /// bodies after the last one with their volumes. An import's warning is left out: its own
    /// check of the parts runs on after the import shows and joins the warning when settled,
    /// whenever that is (`Model::settle_import_checks`), which is not what this compares.
    fn outcome_of(m: &super::super::Model) -> Vec<String> {
        let mut out: Vec<String> = m
            .results
            .iter()
            .map(|r| {
                let warning = if r.import_report.is_some() || r.warning.as_deref().is_some_and(|w| w.starts_with("solid '")) {
                    None
                } else {
                    r.warning.clone()
                };
                format!("{} {:?} {warning:?} stale {}", r.id, r.error, r.stale)
            })
            .collect();
        for b in &m.state().bodies {
            let v = kernel::measure(&b.body).map(|p| format!("{:.9}", p.volume)).unwrap_or_default();
            out.push(format!("{} {v}", b.name));
        }
        out
    }

    /// A successful deferred cut still benefits from the recipe cache, but
    /// another rigor or a request to check each step must do its own work.
    #[test]
    fn a_checked_cut_is_reused_only_in_its_own_validation_mode_and_rigor() {
        use cad_values::Vec3;
        use kernel::{Validation, rigor::Rigor};
        let block = kernel::box_solid(Vec3::ZERO, Vec3::new(8.0, 8.0, 8.0)).unwrap();
        let mut target = ModelBody::new("Block".into(), block, 1);
        target.made = crate::lineage::Made::Before;
        let tool = kernel::box_solid(Vec3::new(4.0, 4.0, 4.0), Vec3::new(12.0, 12.0, 12.0)).unwrap();
        let tools = [crate::lineage::box_tool(tool).with_recipe(Some(7))];
        let cut = |rigor, mode| {
            kernel::with_rigor(rigor, || kernel::validating(mode, || target.cut(&tools, kernel::BoolOp::Cut, mode).unwrap().unwrap().body))
        };
        let (fast, deferred) = cut(Rigor::Fast, Validation::EachFeature);
        assert!(deferred);
        kernel::check_kept(&fast).unwrap();
        let (again, deferred) = cut(Rigor::Fast, Validation::EachFeature);
        assert!(!deferred && again.same_shape(&fast));
        let (certified, deferred) = cut(Rigor::Certified, Validation::EachFeature);
        assert!(deferred && !certified.same_shape(&fast));
        kernel::check_kept(&certified).unwrap();
        let (step, deferred) = cut(Rigor::Certified, Validation::EachStep);
        assert!(!deferred && !step.same_shape(&certified));
        assert!(cut(Rigor::Certified, Validation::EachStep).0.same_shape(&step));
        // With checks off, an edit elsewhere takes the cut made with checks off.
        let (off, deferred) = cut(Rigor::Fast, Validation::Off);
        assert!(!deferred && !off.same_shape(&fast));
        assert!(cut(Rigor::Fast, Validation::Off).0.same_shape(&off));
    }

    /// A window's evaluation never builds a refused cut a second time itself: the second try runs
    /// beside it and counts as a running check, and the evaluation that takes its outcome builds
    /// nothing. It ends as the evaluation that waited. An edit made meanwhile stops the second try.
    #[test]
    fn a_windows_second_try_of_a_refused_cut_is_made_beside_it() {
        use super::super::Model;
        kernel::rigor::following_designs(|| {
            let mut doc = refused_join();
            doc.certify_geometry = false;
            let kind = |operation| crate::FeatureKind::Box {
                corner: crate::point_expr(cad_values::Vec3::new(15.0, 25.0, 5.0)),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation,
                centred: false,
                turn: None,
            };
            doc.add_feature(kind(crate::Operation::Cut), Some("Cut")).unwrap();
            // A feature after it: its evaluation goes on whether or not the check has refused.
            doc.add_feature(kind(crate::Operation::NewBody), Some("Beside")).unwrap();
            let doc = Arc::new(doc);
            let mut waited = Model::new();
            waited.evaluate(&doc);
            let built = |m: &Model| m.cache.lock().unwrap().built;
            let settled = |m: &mut Model| {
                let began = std::time::Instant::now();
                while !m.settle_feature_checks(false) {
                    assert!(began.elapsed().as_secs() < 300 && m.checking_features());
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            };
            let mut shown = Model::new();
            shown.set_background_checks(true);
            shown.evaluate(&doc);
            if !shown.checking_features() {
                return; // One core: the checks run in line.
            }
            assert_eq!(built(&shown), 3, "each feature once");
            settled(&mut shown);
            let mut edited = shown.clone();
            assert!(shown.retry_beside(&doc) && shown.checking_features());
            assert!(shown.saved(&doc).is_none(), "no model is kept while the second try runs");
            settled(&mut shown);
            assert!(!shown.retry_beside(&doc), "it was made: the evaluation is owed");
            let before = built(&shown);
            shown.evaluate(&doc);
            assert_eq!(built(&shown), before, "the evaluation only takes what was made beside it");
            assert!(!shown.checking_features() && !shown.settle_feature_checks(false));
            assert_eq!(outcome_of(&shown), outcome_of(&waited));

            assert!(edited.retry_beside(&doc));
            let retry = edited.feature_checks.clone().unwrap();
            let mut shorter = (*doc).clone();
            shorter.features.truncate(1);
            edited.evaluate(&shorter);
            assert!(retry.cancelled() || !retry.retrying(), "the edit stops it, or it had ended");
            assert!(edited.results.len() == 1 && !edited.is_stale());
        });
    }

    /// A note is said once, and a body whose name ends in another's does not hide the other's.
    #[test]
    fn a_note_inside_another_note_is_still_said() {
        let has = super::super::has_note;
        let mut warning = Some("OtherPlate: left alone".to_owned());
        assert!(!has(warning.as_deref().unwrap(), "Plate: left alone"));
        super::super::append_warning(&mut warning, "Plate: left alone".into());
        assert!(has(warning.as_deref().unwrap(), "Plate: left alone") && has(warning.as_deref().unwrap(), "OtherPlate: left alone"));
        assert!(!has("Plate: left alone here", "Plate: left alone"));
    }

    /// An imported plate, 40 x 20 x 5 mm, with a slot in its side narrower than the tolerance of
    /// the slot's edges: SMLib's check finds coincident edges in it.
    fn plate_with_coincident_edges() -> crate::Document {
        use cad_values::Vec3;
        let plate = kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap();
        let slot = kernel::box_solid(Vec3::new(-1.0, 10.0, 1.0), Vec3::new(4.0, 10.001, 4.0)).unwrap();
        let cut = kernel::boolean(&plate, &slot, kernel::BoolOp::Cut).unwrap().unwrap();
        let mut brep = kernel::query::Query::of(&cut).record().clone();
        let points: Vec<[f64; 3]> = brep.vertices.iter().map(|v| v.point).collect();
        let on_slot = |v: u32| points[v as usize][0] < 4.0 + 1e-6 && (points[v as usize][1] - 10.0005).abs() < 1e-3;
        for e in brep.edges.iter_mut().filter(|e| e.vertices.iter().all(|v| on_slot(*v))) {
            e.tolerance = 2e-3;
            e.vertices.iter().for_each(|v| brep.vertices[*v as usize].tolerance = 2e-3);
        }
        let face_origin = (0..brep.faces.len() as u64).collect();
        let body = kernel::RecordBody {
            name: "Plate".into(),
            path: Vec::new(),
            instance: None,
            color: None,
            paint: None,
            hidden: false,
            placement: None,
            brep: Some(brep),
            face_origin,
            mesh: None,
            copy_of: None,
            own_form: None,
            sheet: false,
            unchecked_faces: Vec::new(),
        };
        let node = kernel::StepNode {
            name: "Plate".into(),
            occurrence: None,
            transform: crate::IDENTITY,
            metadata: Default::default(),
            bodies: vec![0],
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        };
        let mut records = kernel::ImportRecords::new(vec![body], vec![node], Vec::new(), String::new());
        records.native = true;
        let records = Some(kernel::SharedRecords::new(records));
        let mut doc = crate::Document::new("plate with coincident edges");
        let kind = crate::FeatureKind::Import {
            file: "plate.step".into(),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records,
            body_index: None,
        };
        doc.add_feature(kind, Some("Plate")).unwrap();
        doc
    }

    /// #17689: a cut away from the coincident edges an imported plate came in with is taken, and
    /// the feature says what was left as it came in, the same whether the check ran in line or
    /// beside the evaluation, and once however often the model is evaluated.
    #[test]
    fn a_cut_away_from_an_imported_fault_is_taken_and_says_so() {
        use super::super::Model;
        let mut doc = plate_with_coincident_edges();
        let kind = |corner| crate::FeatureKind::Box {
            corner: crate::point_expr(corner),
            length: "10".into(),
            width: "10".into(),
            height: "10".into(),
            operation: crate::Operation::Cut,
            centred: false,
            turn: None,
        };
        let whole = 4000.0 - 4.0 * 0.001 * 3.0;
        let cut = doc.add_feature(kind(cad_values::Vec3::new(35.0, 15.0, -2.0)), Some("Cut")).unwrap();
        for background in [false, true] {
            let mut m = Model::new();
            m.set_validation(kernel::Validation::EachFeature);
            m.set_background_checks(background);
            m.evaluate(&doc);
            assert!(!m.settle_feature_checks(true), "background {background}: {:?}", m.result(cut).unwrap().error);
            for _ in 0..2 {
                let r = m.result(cut).unwrap();
                assert_eq!(r.error, None, "background {background}");
                let warning = r.warning.as_deref().unwrap_or_default();
                assert_eq!(warning.matches("the part came in with faults").count(), 1, "background {background}: {warning}");
                assert!(warning.contains(" near ("), "{warning}");
                let volume = kernel::measure(&m.state().bodies[0].body).unwrap().volume;
                assert!((volume - (whole - 5.0 * 5.0 * 5.0)).abs() < 1e-6, "{volume}");
                m.evaluate(&doc);
                m.settle_feature_checks(true);
            }
        }
        // A cut that parts the plate: the piece with the slot is told of, and both are there.
        let crate::FeatureKind::Box { corner, length, width, height, .. } = &mut doc.feature_mut(cut).unwrap().kind else { panic!("a box") };
        *corner = crate::point_expr(cad_values::Vec3::new(20.0, -5.0, -5.0));
        (*length, *width, *height) = ("5".into(), "30".into(), "20".into());
        let mut m = Model::new();
        m.set_validation(kernel::Validation::EachFeature);
        m.evaluate(&doc);
        assert!(!m.settle_feature_checks(true), "{:?}", m.result(cut).unwrap().error);
        let r = m.result(cut).unwrap();
        assert_eq!(r.error, None);
        assert_eq!(r.warning.as_deref().unwrap_or_default().matches("the part came in with faults").count(), 1, "{:?}", r.warning);
        let volume: f64 = m.state().bodies.iter().map(|b| kernel::measure(&b.body).unwrap().volume).sum();
        assert!(m.state().bodies.len() == 2 && (volume - (whole - 5.0 * 20.0 * 5.0)).abs() < 1e-6, "{volume}");
        // A cut that trims a face with those edges is refused as before.
        doc.feature_mut(cut).unwrap().kind = kind(cad_values::Vec3::new(-5.0, 14.0, -2.0));
        let mut m = Model::new();
        m.evaluate(&doc);
        assert!(m.result(cut).unwrap().error.is_some());
    }

    /// #17689: Split Body by a plane away from the coincident edges an imported plate came in with
    /// gives both pieces, which sum to it, and says what was left as it came in; through a face
    /// that holds them it is refused as before.
    #[test]
    fn a_plane_split_away_from_an_imported_fault_is_taken_and_says_so() {
        use super::super::Model;
        let mut doc = plate_with_coincident_edges();
        let kind = |origin, x, y| crate::FeatureKind::Split {
            body: "Plate".into(),
            plane: crate::PlaneRef::Custom { plane: cad_values::Plane { origin, x, y } },
            keep_name_at: None,
            plane_trim: None,
            tool: None,
            tool_plane: false,
            tool_sheet: Default::default(),
            tool_faces: Vec::new(),
            tool_bodies: Vec::new(),
            tool_body_features: Vec::new(),
            sketch: None,
            line: None,
            curves: Vec::new(),
            extend: true,
            whole_curves: false,
            passed_by_once: true,
        };
        let whole = 4000.0 - 4.0 * 0.001 * 3.0;
        let (at, y, z) = (cad_values::Vec3::new(24.0, 0.0, 0.0), cad_values::Vec3::Y, cad_values::Vec3::Z);
        let split = doc.add_feature(kind(at, y, z), Some("Split")).unwrap();
        // Square to the plate's length, turned round, and slanted.
        let slanted = cad_values::Vec3::new(-0.6, 0.8, 0.0);
        for (x, y, first) in [(y, z, Some(1600.0)), (z, y, Some(1600.0)), (slanted, z, None)] {
            doc.feature_mut(split).unwrap().kind = kind(at, x, y);
            for mode in [kernel::Validation::EachFeature, kernel::Validation::EachStep] {
                let mut m = Model::new();
                m.set_validation(mode);
                m.evaluate(&doc);
                m.settle_feature_checks(true);
                let r = m.result(split).unwrap();
                assert_eq!(r.error, None, "{mode:?} {x:?}");
                let warning = r.warning.as_deref().unwrap_or_default();
                assert_eq!(warning.matches("the part came in with faults").count(), 1, "{mode:?}: {warning}");
                let volumes: Vec<f64> = m.state().bodies.iter().map(|b| kernel::measure(&b.body).unwrap().volume).collect();
                assert_eq!(volumes.len(), 2, "{mode:?}");
                assert!((volumes.iter().sum::<f64>() - whole).abs() < 1e-6, "{mode:?} {x:?}: {volumes:?}");
                assert!(first.is_none_or(|first| volumes.iter().any(|v| (v - first).abs() < 1e-6)), "{mode:?} {x:?}: {volumes:?}");
            }
        }
        // Along the plate, across the end face the slot opens in.
        doc.feature_mut(split).unwrap().kind = kind(cad_values::Vec3::new(0.0, 15.0, 0.0), z, cad_values::Vec3::X);
        let mut m = Model::new();
        m.set_validation(kernel::Validation::EachFeature);
        m.evaluate(&doc);
        m.settle_feature_checks(true);
        assert!(m.result(split).unwrap().error.is_some());
    }

    /// A fast refusal must rebuild the cut exactly once at certified rigor. The
    /// rejected boolean must not satisfy that retry from the target's recipe cache.
    #[test]
    fn a_refused_cut_retries_once_and_still_refuses_the_bad_block() {
        use super::super::Model;
        kernel::rigor::following_designs(|| {
            let mut doc = refused_join();
            doc.certify_geometry = false;
            let cut = doc
                .add_feature(
                    crate::FeatureKind::Box {
                        corner: crate::point_expr(cad_values::Vec3::new(15.0, 25.0, 5.0)),
                        length: "10".into(),
                        width: "10".into(),
                        height: "10".into(),
                        operation: crate::Operation::Cut,
                        centred: false,
                        turn: None,
                    },
                    Some("Cut"),
                )
                .unwrap();
            let mut reference = None;
            for (certified, background) in [(true, false), (false, false), (false, true)] {
                doc.certify_geometry = certified;
                let mut m = Model::new();
                m.set_validation(kernel::Validation::EachFeature);
                m.set_background_checks(background);
                m.evaluate(&doc);
                if m.settle_feature_checks(true) {
                    m.evaluate(&doc);
                }
                assert!(!m.checking_features());
                let message = m.result(cut).unwrap().error.as_deref().expect("bad cut accepted");
                assert!(message.contains("check refuses the result"), "{message}");
                let built = m.cache.lock().unwrap().built;
                assert_eq!(built, if certified { 2 } else { 3 }, "one import, one cut, and only fast retries");
                let outcome = outcome_of(&m);
                assert_eq!(&outcome, reference.get_or_insert_with(|| outcome.clone()));
            }
        });
    }

    /// The window's evaluation shows its results before the checks of its last features end
    /// (`Model::set_background_checks`). Settled, and evaluated again where a check refused,
    /// it ends with the results, errors and warnings of the evaluation that waited for them,
    /// for a design whose features pass and for one whose join the check refuses. While a check
    /// runs, a save keeps no model.
    #[test]
    fn checks_left_running_end_as_the_evaluation_that_waited() {
        use super::super::Model;
        let good = {
            let mut doc = crate::Document::new("good");
            for i in 0..4 {
                let kind = crate::FeatureKind::Box {
                    corner: crate::point_expr(cad_values::Vec3::new(i as f64 * 5.0, 0.0, 0.0)),
                    length: "8".into(),
                    width: "8".into(),
                    height: "8".into(),
                    operation: if i == 0 { crate::Operation::NewBody } else { crate::Operation::Join },
                    centred: false,
                    turn: None,
                };
                doc.add_feature(kind, None).unwrap();
            }
            doc
        };
        let mut refused = refused_join();
        refused
            .add_feature(
                crate::FeatureKind::Box {
                    corner: crate::point_expr(cad_values::Vec3::new(15.0, 25.0, 5.0)),
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: crate::Operation::Join,
                    centred: false,
                    turn: None,
                },
                Some("Join"),
            )
            .unwrap();
        for (name, doc) in [("good", &good), ("refused", &refused)] {
            let mut waited = Model::new();
            waited.evaluate(doc);
            let mut shown = Model::new();
            shown.set_background_checks(true);
            shown.evaluate(doc);
            if shown.checking_features() {
                assert!(shown.saved(doc).is_none(), "{name}: no model is kept while a check runs");
            }
            if shown.settle_feature_checks(true) {
                assert!(shown.is_stale(), "{name}: a refusal leaves the results stale until evaluated");
                shown.evaluate(doc);
            }
            assert!(!shown.checking_features() && !shown.settle_feature_checks(false));
            assert_eq!(outcome_of(&shown), outcome_of(&waited), "{name}");
            // The cache holds what the checks passed: evaluated again, nothing is computed.
            shown.evaluate(doc);
            assert_eq!(outcome_of(&shown), outcome_of(&waited), "{name}");
        }
    }

    /// With no check running a result is stored at once; once the checks pass, so is every
    /// result that waited for them.
    #[test]
    fn passed_checks_store_what_waited() {
        let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
        let mut c = checks();
        c.store(0, entry(10), &cache, &kept);
        assert_eq!(cache.lock().unwrap().len(), 1);
        assert!(c.start(1, 101, 11, saved(), failure(), later(Ok(()))).is_ok());
        c.store(1, entry(11), &cache, &kept);
        c.store(2, entry(12), &cache, &kept);
        assert!(c.settle(true, false, &cache, &kept).is_none());
        assert_eq!(cache.lock().unwrap().len(), 3);
    }

    #[test]
    fn overlap_checks_are_capped_to_pool_size() {
        let c = Checks::new(kernel::Validation::EachFeature);
        assert!(c.most >= 1 && c.most <= MAX_OVERLAP_CHECKS, "most={} exceeds cap {}", c.most, MAX_OVERLAP_CHECKS);
    }

    /// A refusal stops the checks still running after it, whose results it drops (they used to
    /// run to their end): one detached before the refusal is stopped, one detached after it runs.
    /// The refusal and what is stored are as before.
    #[test]
    fn a_refusal_stops_the_checks_after_it() {
        let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
        let body = kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let after = ModelState { bodies: vec![ModelBody::new("Part".into(), body, 1)], ..ModelState::default() };
        let _scope = super::super::EvalValidationGuard::new(kernel::Validation::EachFeature);
        let mut c = checks();
        assert!(c.start(0, 100, 10, saved(), failure(), later(Err(KernelError::Failed("refused".into())))).is_ok());
        // Feature 1's check, detached while feature 0's runs: it runs once the refusal is settled.
        let detached = c.detach(&ModelState::default(), &after).unwrap();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (found, seen) = std::sync::mpsc::channel();
        let check = move || {
            let _ = wait.recv();
            let r = super::super::run_kept(detached, Vec::new(), &Threads::new(0));
            let _ = found.send(r.clone());
            r
        };
        assert!(c.start(1, 101, 11, saved(), failure(), check).is_ok());
        c.store(1, entry(11), &cache, &kept);
        let Settlement::Refused(refused) = c.settle(true, false, &cache, &kept).expect("refused") else { panic!("refused") };
        assert_eq!((refused.index, &refused.failure.error), (0, &KernelError::Failed("refused".into())));
        assert!(!c.running() && cache.lock().unwrap().is_empty());
        let _ = go.send(());
        let stopped = seen.recv().unwrap();
        assert!(stopped.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "{stopped:?}");
        // The checks started after the refusal run to their end.
        let again = c.detach(&ModelState::default(), &after).unwrap();
        assert!(c.start(1, 101, 11, saved(), failure(), move || super::super::run_kept(again, Vec::new(), &Threads::new(0))).is_ok());
        c.store(1, entry(11), &cache, &kept);
        assert!(c.settle(true, false, &cache, &kept).is_none());
        assert_eq!(cache.lock().unwrap().len(), 1);
        assert!(!c.cancel.cancelled(), "a refusal does not cancel the batch");
    }

    /// A check detached under the evaluation's own token (`progress::watch`) still stops when the
    /// window cancels the batch after `detach` returned, and when that token stops.
    #[test]
    fn a_check_detached_under_the_evaluations_token_stops_with_the_batch() {
        let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
        let body = kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let after = ModelState { bodies: vec![ModelBody::new("Part".into(), body, 1)], ..ModelState::default() };
        let _scope = super::super::EvalValidationGuard::new(kernel::Validation::EachFeature);
        for by_batch in [true, false] {
            let mut c = checks();
            let evaluation = kernel::Stop::new();
            let detached = evaluation.within(|| c.detach(&ModelState::default(), &after)).unwrap();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let (found, seen) = std::sync::mpsc::channel();
            let check = move || {
                let _ = wait.recv();
                let r = super::super::run_kept(detached, Vec::new(), &Threads::new(0));
                let _ = found.send(r.clone());
                r
            };
            assert!(c.start(0, 100, 10, saved(), failure(), check).is_ok());
            if by_batch {
                c.cancel.cancel();
            } else {
                evaluation.stop();
            }
            let _ = go.send(());
            let r = seen.recv().unwrap();
            assert!(r.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "by batch {by_batch}: {r:?}");
            if by_batch {
                assert!(matches!(c.settle(true, false, &cache, &kept), Some(Settlement::Cancelled { from: 0 })));
            } else {
                assert!(matches!(c.settle(true, false, &cache, &kept), Some(Settlement::Refused(_))));
            }
        }
    }

    /// The checks of a feature's bodies run side by side (`run_kept` with spare threads,
    /// #28622) end as the loop in order did: the same verdict, the same first failing body, the
    /// same message.
    mod kept_side_by_side {
        use super::*;
        use crate::eval::{KEPT_THREADS, kept_refused_with_faces, run_kept};
        use cad_values::Vec3;
        use kernel::Body;

        /// `run_kept` before #28622: the checks in order, the first that fails is the error.
        fn in_order(checks: Vec<(String, kernel::KeptCheck)>, inputs: &[(ModelBody, bool)]) -> kernel::Result<()> {
            for (name, check) in checks {
                check.run().map_err(|e| kept_refused_with_faces(&name, e, inputs))?;
            }
            Ok(())
        }

        fn good(i: usize) -> Body {
            kernel::box_solid(Vec3::new(3.0 * i as f64, 0.0, 0.0), Vec3::new(1.0 + 0.1 * i as f64, 1.0, 1.0)).unwrap()
        }

        /// A block SMLib's check refuses.
        fn bad() -> Body {
            kernel::step_import(&std::fs::read_to_string(kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH).unwrap()).unwrap().bodies.remove(0).body
        }

        fn named(bodies: &[(&str, &Body)]) -> Vec<(String, Body)> {
            bodies.iter().map(|(name, body)| (name.to_string(), Body::clone(body))).collect()
        }

        /// A body the feature replaced, as `replaced` gives it: used up or not.
        fn input(name: &str, body: &Body, used_up: bool) -> (ModelBody, bool) {
            (ModelBody::new(name.to_string(), body.clone(), 1), used_up)
        }

        fn detached(bodies: &[(String, Body)]) -> Vec<(String, kernel::KeptCheck)> {
            bodies.iter().map(|(name, body)| (name.clone(), kernel::detach_kept(body))).collect()
        }

        /// Both ways on the same bodies, with up to `threads` side by side (this one and the
        /// others free).
        fn both(bodies: &[(String, Body)], inputs: &[(ModelBody, bool)], threads: usize) -> (kernel::Result<()>, kernel::Result<()>) {
            let pool = Threads::new(threads.saturating_sub(1));
            (in_order(detached(bodies), inputs), run_kept(detached(bodies), inputs.to_vec(), &pool))
        }

        #[test]
        fn side_by_side_ends_as_in_order_on_random_bodies() {
            let bad = bad();
            let mut seed: u64 = 0x2862_2862;
            let mut next = |n: u64| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((seed >> 33) % n) as usize
            };
            let pick = |i: usize, failing: bool| if failing { bad.clone() } else { good(i) };
            let mut refused = 0;
            for case in 0..24 {
                let n = next(10);
                let bodies: Vec<(String, Body)> = (0..n).map(|i| (format!("Body{}", next(4)), pick(i, next(4) == 0))).collect();
                // Inputs naming some of the bodies, some used up, some failing the check.
                let inputs: Vec<(ModelBody, bool)> =
                    (0..next(4)).map(|i| input(&format!("Body{}", next(5)), &pick(i, next(3) == 0), next(2) == 0)).collect();
                let threads = [1, 2, 3, 4, 8][next(5)];
                let (want, got) = both(&bodies, &inputs, threads);
                refused += usize::from(want.is_err());
                assert_eq!(got, want, "case {case}: {n} bodies on {threads} threads");
            }
            assert!(refused > 0 && refused < 24, "some random cases refuse a body, not all: {refused}");
        }

        #[test]
        fn side_by_side_ends_as_in_order_at_the_edges() {
            let bad = bad();
            let (a, b, c) = (good(0), good(1), good(2));
            let cases = [
                Vec::new(),
                named(&[("A", &a)]),
                named(&[("Bad", &bad)]),
                named(&[("A", &a), ("B", &b), ("C", &c)]),
                named(&[("Bad", &bad), ("A", &a), ("B", &b)]),
                named(&[("A", &a), ("B", &b), ("Bad", &bad)]),
                named(&[("Bad1", &bad), ("Bad2", &bad), ("Bad3", &bad)]),
                named(&[("A", &a), ("Bad1", &bad), ("B", &b), ("Bad2", &bad)]),
                // The same body twice, under one name and under two.
                named(&[("A", &a), ("A", &a), ("Bad", &bad), ("Bad", &bad)]),
                named(&[("Same", &bad), ("Same", &bad)]),
            ];
            let inputs = [input("Bad", &bad, false), input("B", &b, true)];
            for (k, bodies) in cases.iter().enumerate() {
                for threads in [0, 1, 2, 3, 100] {
                    let (want, got) = both(bodies, &inputs, threads);
                    assert_eq!(got, want, "case {k} on {threads} threads");
                }
            }
            let (want, _) = both(&cases[7], &inputs, 4);
            let first = want.unwrap_err().to_string();
            assert!(first.contains("body `Bad1`") && !first.contains("Bad2"), "the first failing body is named: {first}");
        }

        /// The threads the checks run on are this one and those the batch has free, never more:
        /// all of them in order when none is free, or when there is one body.
        #[test]
        fn side_by_side_takes_only_the_free_threads() {
            let bodies: Vec<(String, Body)> = (0..16).map(|i| (format!("Body{i}"), good(i))).collect();
            let threads = |pool: &Threads, bodies: &[(String, Body)]| {
                assert!(run_kept(detached(bodies), Vec::new(), pool).is_ok());
                KEPT_THREADS.with(std::cell::Cell::get)
            };
            let pool = Threads::new(3);
            let all_free = threads(&pool, &bodies);
            let other = pool.take(2);
            let one_free = threads(&pool, &bodies);
            let rest = pool.take(5);
            let none_free = threads(&pool, &bodies);
            println!("threads for 16 bodies: {all_free} with 3 free, {one_free} with 1 free, {none_free} with none");
            assert_eq!((all_free, one_free, none_free, rest.count()), (4, 2, 1, 1));
            assert_eq!(threads(&Threads::new(3), &bodies[..1]), 1, "one body runs in order");
            drop(other);
            drop(rest);
            assert_eq!(pool.take(10).count(), 3, "every thread taken is given back");
        }

        /// The batch's check threads never pass its most: each feature check holds one while it
        /// runs (given back when it ends, also by a panic), and the checks of several bodies take
        /// only what is left.
        #[test]
        fn check_threads_never_pass_the_batchs_most() {
            let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
            let mut c = checks();
            let pool = c.threads();
            assert_eq!(pool.take(10).count(), 4);
            // Two takes at once share the four.
            let (a, b, z) = (pool.take(3), pool.take(3), pool.take(1));
            assert_eq!((a.count(), b.count(), z.count()), (3, 1, 0));
            drop(a);
            drop(b);
            drop(z);
            let mut release = Vec::new();
            for k in 0..5 {
                let (tx, rx) = std::sync::mpsc::channel::<()>();
                release.push(tx);
                let held = move || -> kernel::Result<()> {
                    let _ = rx.recv();
                    Ok(())
                };
                assert!(c.start(k, 100 + k as u64, k as u64, saved(), failure(), held).is_ok());
                assert_eq!(pool.take(10).count(), 3usize.saturating_sub(k), "{} checks running", k + 1);
            }
            drop(release);
            assert!(c.settle(true, false, &cache, &kept).is_none());
            assert_eq!(pool.take(10).count(), 4, "the ended checks gave theirs back");
            let panics = || -> kernel::Result<()> { panic!("a check that panics") };
            assert!(c.start(5, 105, 5, saved(), failure(), panics).is_ok());
            assert!(c.settle(true, false, &cache, &kept).is_some(), "the panic refuses the feature");
            assert_eq!(pool.take(10).count(), 4, "a check that panicked gave its thread back");
        }

        /// A check that says on which thread it ran, then ends with `r`.
        fn sends(tx: &std::sync::mpsc::Sender<std::thread::ThreadId>, r: kernel::Result<()>) -> impl FnOnce() -> kernel::Result<()> + Send + 'static {
            let tx = tx.clone();
            move || {
                let _ = tx.send(std::thread::current().id());
                r
            }
        }

        /// A feature check started while the checks of several bodies hold the threads left runs
        /// here, as one whose thread cannot start: the threads held never pass the batch's most.
        #[test]
        fn a_feature_check_runs_here_while_the_body_checks_hold_the_rest() {
            let (cache, kept) = (Mutex::new(EvalCache::default()), KeptSlot(None));
            let mut c = checks();
            let pool = c.threads();
            let here = std::thread::current().id();
            let (tx, rx) = std::sync::mpsc::channel();
            // One feature check running, the checks of its several bodies holding the 3 others.
            let (release, wait) = std::sync::mpsc::channel::<()>();
            let blocked = move || -> kernel::Result<()> {
                let _ = wait.recv();
                Ok(())
            };
            assert!(c.start(0, 100, 0, saved(), failure(), blocked).is_ok());
            let more = pool.take(10);
            assert_eq!((more.count(), pool.held()), (3, (4, 3)));
            // The next features' checks run here, passing or refusing as on a thread of their own.
            assert!(c.start(1, 101, 1, saved(), failure(), sends(&tx, Ok(()))).is_ok());
            assert_eq!(rx.recv().unwrap(), here);
            let refused = c.start(2, 102, 2, saved(), failure(), sends(&tx, Err(KernelError::Failed("refused".into()))));
            assert_eq!(refused, Err(KernelError::Failed("refused".into())));
            assert_eq!(rx.recv().unwrap(), here);
            assert_eq!(pool.held(), (4, 3), "never past the batch's most");
            // Once they give their threads back, the next check runs on its own thread again.
            drop(more);
            assert!(c.start(3, 103, 3, saved(), failure(), sends(&tx, Ok(()))).is_ok());
            assert_ne!(rx.recv().unwrap(), here);
            drop(release);
            assert!(c.settle(true, false, &cache, &kept).is_none());
            assert_eq!(pool.held(), (0, 0));
        }
    }
}
