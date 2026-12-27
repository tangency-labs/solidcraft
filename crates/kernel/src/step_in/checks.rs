//! The check of an import's parts, run after the parts are read: on a worker thread beside
//! whatever the caller does next (the design opens at the speed of the read), later on the
//! reading thread between a window's frames when that thread asks for it (the browser's page:
//! [`ImportChecks::defer_on_this_thread`]), or before the read returns where no thread can start
//! (a browser worker).
//!
//! Each part is checked once per class of the placements of its instances
//! ([`super::check_class`]): a part placed many times rigidly is checked once, and its warning
//! counts every instance of it. The check is scx's, at `Scope::Import` (the scope scx gives
//! imported bodies), of the body placed as an operation takes it. What the checks found
//! ([`ImportChecks::issues`]) is in the order the parts were read, whichever thread finished
//! first, so a window shows the same warnings in the same order every time.
//!
//! scx's STEP build heals a part its own check faults as it builds it, when asked
//! ([`crate::heals_tolerance_defects`]), so the parts checked here are the parts as healed and no
//! heal runs here: [`ImportChecks::heals`] is only the heals of an import kept between runs.
//!
//! A window shows a run as a row with how far it is ([`ImportCheckProgress`]) and a Cancel
//! ([`ImportChecks::cancel`]); a stopped run keeps nothing it found.

use std::sync::{
    Arc, Condvar, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

use super::{ImportIssue, IssueKind};
use crate::body::Body;

/// One body to check: the first instance of a part under one class of its placements.
pub(super) struct Job {
    pub item: u64,
    /// The part's own name in the file.
    pub part: String,
    /// How the warning names it (`solid 'x'`, or with its placement that scales it).
    pub what: String,
    /// How the profile names the part (`solid 'x'`, or `item #n`).
    pub label: String,
    /// The body placed, as an operation on it takes it.
    pub body: Body,
    /// Instances of the part under this class of placement.
    pub times: usize,
}

/// What one check found.
#[derive(Clone, Debug)]
enum Outcome {
    /// It passes: nothing definite is found.
    Passes,
    /// It fails: how many faults, and the first, worded for the warning.
    NeedsRepair { faults: usize, first: String },
    /// It cannot run: why, worded for the warning.
    CouldNotRun(String),
    /// The token over the checks stopped it.
    Stopped,
}

/// Check `job`'s body under the token of this thread.
fn check(job: &Job) -> Outcome {
    // On a worker thread: the span says which part it checks (#22473).
    let _span = solidcraft_profile::span("import", "step.check").arg("part", &job.label);
    check_body(&job.body)
}

/// scx's check of `body` at `Scope::Import`. A mesh body has nothing to check. A definite
/// finding is a fault, but for a vertex that is not manifold alone, which the check after each
/// feature passes with a warning (`crate::scx::queries`): the import's check and that check
/// agree, so a part every operation takes is never said to need repair. What the check leaves
/// undecided is no fault.
fn check_body(body: &Body) -> Outcome {
    if body.is_mesh() {
        return Outcome::Passes;
    }
    let brep = match body.scx() {
        Ok(brep) => brep,
        Err(e) => return Outcome::CouldNotRun(format!("the check could not run: {e}")),
    };
    let found = crate::scx::with_cx(|cx| scx_check::check(brep, cx, scx_check::Scope::Import));
    match found {
        Ok(found) => {
            let faults: Vec<&scx_check::Finding> = found.list.iter().filter(|f| !matches!(f, scx_check::Finding::VertexNotManifold { .. })).collect();
            match faults.first() {
                None => Outcome::Passes,
                Some(first) => Outcome::NeedsRepair { faults: faults.len(), first: format!("{first:?}") },
            }
        }
        Err(scx_check::CheckError::Cancelled) => Outcome::Stopped,
        Err(_) if crate::stop::current().is_some_and(|s| s.is_stopped()) => Outcome::Stopped,
        Err(e) => Outcome::CouldNotRun(format!("the check could not run: {}", e.name())),
    }
}

/// The issues of `jobs` given their outcomes (in the same order), and whether one was stopped.
fn settle(jobs: &[Job], outcomes: &[Outcome]) -> Settled {
    let mut issues = Vec::new();
    let mut stopped = false;
    for (job, outcome) in jobs.iter().zip(outcomes) {
        let why = match outcome {
            Outcome::Passes => continue,
            Outcome::Stopped => {
                stopped = true;
                continue;
            }
            Outcome::NeedsRepair { faults, first } => format!("the check finds {faults} fault(s), first {first}"),
            Outcome::CouldNotRun(why) => why.clone(),
        };
        let msg = format!("{}: needs repair before it can be modelled: {why}", job.what);
        let detail = if job.times > 1 { format!("{msg} (×{})", job.times) } else { msg };
        issues.push(ImportIssue {
            kind: IssueKind::NeedsRepair,
            item: Some(job.item),
            part: job.part.clone(),
            paths: Vec::new(),
            faces: 0,
            times: job.times,
            detail,
        });
    }
    Settled { issues: Arc::new(issues), stopped, heals: None }
}

/// Check `jobs` on up to `workers` threads, under `over` too when given, and under the run's own
/// token; then say what they found.
fn run(shared: &Shared, jobs: &[Job], workers: usize, over: Option<crate::stop::Stop>) {
    // A test that holds the runs open ([`ImportChecks::hold_open_for_tests`]) lets this one end.
    drop(HOLD_OPEN.read().unwrap_or_else(PoisonError::into_inner));
    shared.begin(jobs.len());
    // Whatever happens here, a waiter is woken: a panic outside the per-check guard ends the run
    // as stopped (its list incomplete) instead of leaving `wait` blocked.
    let settled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::stop::scoped(over, || {
            shared.stop.within(|| {
                let outcomes: Vec<Outcome> = crate::par::map_on_threads(jobs, workers.max(1), |job| {
                    let outcome = check(job);
                    shared.item_finished();
                    outcome
                })
                .into_iter()
                .map(|o| o.unwrap_or_else(|| Outcome::CouldNotRun("the check could not run: it failed in the kernel".into())))
                .collect();
                settle(jobs, &outcomes)
            })
        })
    }));
    let mut settled = settled.unwrap_or_else(|_| Settled { issues: Arc::default(), stopped: true, heals: None });
    // A Cancel can arrive after the last check returned but before this settlement: the run is
    // stopped, and nothing it found is kept.
    if shared.stop.is_stopped() {
        settled.stopped = true;
        settled.heals = None;
    }
    shared.finish(settled);
}

/// One body of an import replaced by its part healed ([`ImportHeals`]).
#[derive(Clone, Debug)]
pub struct HealedBody {
    /// The body's index in [`super::StepImport::bodies`].
    pub index: usize,
    /// The healed part, placed and dressed as the body was.
    pub body: Body,
    /// The file face of each of its faces.
    pub face_origin: Vec<u64>,
    /// For each of its faces, the face of the body as read it was (the heal only removes
    /// faces): what a reference to a face of the body as read finds in it.
    pub face_source: Vec<usize>,
}

/// The bodies of an import whose parts the checks healed, in the order of the import's bodies
/// ([`ImportChecks::heals`]).
#[derive(Debug)]
pub struct ImportHeals {
    bodies: Vec<HealedBody>,
    digest: u64,
}

impl ImportHeals {
    /// The healed body that replaces the import's body `index`, if its part was healed.
    pub fn body(&self, index: usize) -> Option<&HealedBody> {
        self.bodies.binary_search_by_key(&index, |b| b.index).ok().and_then(|i| self.bodies.get(i))
    }

    /// The healed bodies, by index.
    pub fn bodies(&self) -> &[HealedBody] {
        &self.bodies
    }

    /// A digest of what was healed (which bodies, and their faces' file faces). It does not hash
    /// the healed geometry: the heal of a file is the same every time (deterministic, whatever
    /// the threads), and a heal is only ever compared with heals of the same text, so equal heals
    /// of one file have equal digests.
    pub fn digest(&self) -> u64 {
        self.digest
    }

    fn new(mut bodies: Vec<HealedBody>) -> ImportHeals {
        use std::hash::{Hash, Hasher};
        bodies.sort_by_key(|b| b.index);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        "import heals".hash(&mut h);
        for b in &bodies {
            (b.index, b.body.face_count(), &b.face_origin, &b.face_source).hash(&mut h);
        }
        // Never 0, which says "no heals" to a digest that folds this in.
        ImportHeals { digest: h.finish() | 1, bodies }
    }
}

/// What the checks of an import found, once all have run.
#[derive(Clone, Debug)]
struct Settled {
    /// A `NeedsRepair` issue for each part a check fails or could not run on, in read order.
    issues: Arc<Vec<ImportIssue>>,
    /// A token stopped a check: the list is not complete.
    stopped: bool,
    /// The bodies whose parts were healed (none when stopped).
    heals: Option<Arc<ImportHeals>>,
}

/// Held for writing by a test that keeps the check runs open ([`ImportChecks::hold_open_for_tests`]).
static HOLD_OPEN: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// A run whose checks wait to run on the thread that started it, a part at a time, between the
/// frames of a window with no other thread to run them on ([`ImportChecks::defer_on_this_thread`]):
/// the work [`run`] does, in the same order and under the same tokens, with what is done so far.
struct Deferred {
    jobs: Vec<Job>,
    over: Option<crate::stop::Stop>,
    /// The outcomes of the jobs checked so far, in job order.
    outcomes: Vec<Outcome>,
}

impl Deferred {
    /// Check one part, then the next while `more` says so; what the run found once the last is
    /// done. Under the run's tokens ([`Shared::run_deferred`]).
    fn advance(&mut self, shared: &Shared, more: &mut dyn FnMut() -> bool) -> Option<Settled> {
        loop {
            // Stopped (a Cancel, or the caller's token): a stopped run keeps nothing it found, so
            // the parts left are not run one by one to say so.
            if shared.stop.is_stopped() || crate::stop::current().is_some_and(|s| s.is_stopped()) {
                return Some(Settled { issues: Arc::default(), stopped: true, heals: None });
            }
            let Some(job) = self.jobs.get(self.outcomes.len()) else { return Some(settle(&self.jobs, &self.outcomes)) };
            // As `run`'s `map_on_threads` checks it: guarded, under the caller's scopes.
            let outcome = crate::par::map_on_threads(std::slice::from_ref(job), 1, check).pop().flatten();
            self.outcomes.push(outcome.unwrap_or_else(|| Outcome::CouldNotRun("the check could not run: it failed in the kernel".into())));
            shared.item_finished();
            if self.outcomes.len() == self.jobs.len() {
                return Some(settle(&self.jobs, &self.outcomes));
            }
            if !more() {
                return None;
            }
        }
    }
}

thread_local! {
    /// This thread's import checks wait to be run ([`ImportChecks::defer_on_this_thread`]).
    static DEFERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The runs this thread deferred, oldest first, with the [`TICKS`] at which each was deferred.
    static DEFERRED: std::cell::RefCell<Vec<(u64, std::sync::Weak<Shared>)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// How many times this thread has called [`ImportChecks::run_deferred`].
    static TICKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count one more call of [`ImportChecks::run_deferred`] or [`ImportChecks::hold_deferred`]: a frame.
fn next_tick() -> u64 {
    TICKS.with(|t| {
        t.set(t.get().saturating_add(1));
        t.get()
    })
}

/// Drop the deferred runs nobody holds any more (their checks stopped with them) and those that
/// ended (a waiter ran them).
fn keep_deferred(runs: &mut Vec<(u64, std::sync::Weak<Shared>)>) {
    runs.retain(|(_, run)| run.upgrade().is_some_and(|run| run.is_deferred()));
}

/// How a run of the checks ended, for what is kept of its import ([`ImportChecks::after_end`]).
#[derive(Clone, Debug)]
pub(super) enum Ended {
    /// It ran to the end: what it found, and the parts it healed.
    Found { issues: Arc<Vec<ImportIssue>>, heals: Option<Arc<ImportHeals>> },
    /// A token stopped it: what it found is not complete.
    Stopped,
}

impl Ended {
    fn of(settled: &Settled) -> Ended {
        if settled.stopped { Ended::Stopped } else { Ended::Found { issues: settled.issues.clone(), heals: settled.heals.clone() } }
    }
}

/// What runs when the checks end ([`ImportChecks::after_end`]).
pub(super) type AfterEnd = Box<dyn FnOnce(Ended) + Send>;

/// A new run's number, which names its row in the operations panel.
static NEXT_RUN: AtomicU64 = AtomicU64::new(1);

/// Which of an import's two background stages is under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportCheckStage {
    /// The check of the parts, one or more at a time.
    Checking,
    /// Healing the parts the checks failed.
    Healing,
}

/// How far an import's background checks are, for a window's operations panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportCheckProgress {
    /// The stage under way.
    pub stage: ImportCheckStage,
    /// Parts (or, healing, items) finished of `total`.
    pub done: usize,
    pub total: usize,
    /// A token stopped the run: it is finishing, and nothing it finds is kept.
    pub cancelled: bool,
}
struct Shared {
    /// The run's number: names its row in the operations panel while it runs, so a later check
    /// of the same import is not taken for this one.
    serial: u64,
    /// Stops the checks when nobody holds the import any more, or a Cancel.
    stop: crate::stop::Stop,
    settled: Mutex<Option<Settled>>,
    done: Condvar,
    /// Called once when the run ends ([`Shared::finish`]): a window's request for the frame its
    /// result needs, instead of polling [`ImportChecks::is_running`] while it runs.
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Run once when the run ends, apart from the window's `wake`, with its [`Ended`] outcome:
    /// keeping the checked import in the import store ([`super::store`]).
    after: Mutex<Vec<AfterEnd>>,
    /// The stage under way and how far it is ([`ImportChecks::progress`]).
    progress: Mutex<Progress>,
    /// The checks still to run, when they wait for the thread that started them
    /// ([`ImportChecks::defer_on_this_thread`]); `None` once they run, or when a thread runs them.
    deferred: Mutex<Option<Box<Deferred>>>,
}

/// What [`Shared::progress`] reports, kept together so a window never sees a stage's new
/// total beside the last stage's count.
#[derive(Clone, Copy, Debug)]
struct Progress {
    stage: ImportCheckStage,
    done: usize,
    total: usize,
}

impl Shared {
    /// Start checking `total` parts, none finished yet.
    fn begin(&self, total: usize) {
        if let Ok(mut progress) = self.progress.lock() {
            *progress = Progress { stage: ImportCheckStage::Checking, done: 0, total };
        }
    }

    /// One part's check is done.
    fn item_finished(&self) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.done = progress.done.saturating_add(1).min(progress.total);
        }
    }

    /// How far the run is, `None` once it ended (its result is [`Shared::settled`]).
    fn progress(&self) -> Option<ImportCheckProgress> {
        if self.settled.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return None;
        }
        let progress = *self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        Some(ImportCheckProgress { stage: progress.stage, done: progress.done, total: progress.total, cancelled: self.stop.is_stopped() })
    }

    fn finish(&self, settled: Settled) {
        let ended = Ended::of(&settled);
        // The lock is released before `wake` is taken: `set_wake` locks them in the other order.
        *self.settled.lock().unwrap_or_else(PoisonError::into_inner) = Some(settled);
        let wake = self.wake.lock().unwrap_or_else(PoisonError::into_inner).take();
        let after = std::mem::take(&mut *self.after.lock().unwrap_or_else(PoisonError::into_inner));
        self.done.notify_all();
        if let Some(wake) = wake {
            wake();
        }
        for f in after {
            f(ended.clone());
        }
    }

    /// Keep `f` for [`Shared::finish`], unless the run ended already: given back then, for the
    /// caller to run.
    fn set_after(&self, f: AfterEnd) -> Option<AfterEnd> {
        let mut after = self.after.lock().unwrap_or_else(PoisonError::into_inner);
        if self.settled.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return Some(f);
        }
        after.push(f);
        None
    }

    /// Keep `wake` for [`Shared::finish`], unless the run ended already: `false` then, and the
    /// caller wakes itself.
    fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) -> bool {
        let mut slot = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
        if self.settled.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return false;
        }
        if slot.is_none() {
            *slot = Some(wake);
        }
        true
    }

    fn settled(&self) -> Option<Settled> {
        self.settled.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The checks wait to be run on this thread ([`Self::run_deferred`]).
    fn is_deferred(&self) -> bool {
        self.deferred.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }

    /// Run the deferred checks a part at a time while `more` says so (one part at least), as
    /// [`run`] runs them: under the caller's token given when they started and the run's own, a
    /// panic ending the run as stopped. Whether they have ended (also when none were deferred).
    fn run_deferred(&self, more: &mut dyn FnMut() -> bool) -> bool {
        let taken = self.deferred.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(mut deferred) = taken else { return true };
        let over = deferred.over.clone();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::stop::scoped(over, || self.stop.within(|| deferred.advance(self, more)))
        }));
        let mut settled = match ran {
            Ok(Some(settled)) => settled,
            Ok(None) => {
                *self.deferred.lock().unwrap_or_else(PoisonError::into_inner) = Some(deferred);
                return false;
            }
            Err(_) => Settled { issues: Arc::default(), stopped: true, heals: None },
        };
        // As in `run`: a Cancel after the last part is a stopped run, nothing it found kept.
        if self.stop.is_stopped() {
            settled.stopped = true;
            settled.heals = None;
        }
        self.finish(settled);
        true
    }

    fn wait(&self) -> Settled {
        // Deferred checks have no thread to wait for: the waiter runs them.
        self.run_deferred(&mut || true);
        let mut g = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(s) = g.as_ref() {
                return s.clone();
            }
            g = self.done.wait(g).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// [`Shared::wait`], polling `stop` every [`WAIT_POLL`]: `None` once it says stop while the
    /// run has not ended.
    fn wait_until(&self, mut stop: impl FnMut() -> bool) -> Option<Settled> {
        // Deferred checks have no thread to wait for: the waiter runs them, a part at a time,
        // until they end or it stops (leaving the rest deferred). They run under the run's own
        // tokens, which replace the waiter's, so the waiter's token is read here first.
        let waiter = crate::stop::current();
        let waiter_stopped = || waiter.as_ref().is_some_and(|s| s.is_stopped());
        if self.is_deferred() && (stop() || !self.run_deferred(&mut || !stop() && !waiter_stopped())) {
            return None;
        }
        let mut g = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(s) = g.as_ref() {
                return Some(s.clone());
            }
            if stop() {
                return None;
            }
            let (next, _) = self.done.wait_timeout(g, WAIT_POLL).unwrap_or_else(PoisonError::into_inner);
            g = next;
        }
    }
}

/// How often [`ImportChecks::wait_until`] asks its caller whether to stop waiting.
const WAIT_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// How a caller's interruptible wait for an import's check ended ([`ImportChecks::wait_until`]).
#[derive(Clone, Debug, PartialEq)]
pub enum ImportCheckWait {
    /// The checks ran to the end, finding these issues.
    Finished(Arc<Vec<ImportIssue>>),
    /// The check run itself was stopped (Cancel); nothing it found is kept.
    Cancelled,
    /// The caller's stop fired while the checks are still running; the run itself was left running.
    Stopped,
}

/// Held by every copy of the import's report: the checks stop when the last copy goes.
struct Handle(Arc<Shared>);

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.stop.stop();
    }
}

/// The check of an import's parts ([`super::ImportReport::checks`]), running or done. Copies
/// share the one run; the run stops when no copy is left.
#[derive(Clone, Default)]
pub struct ImportChecks(Option<Arc<Handle>>);

impl std::fmt::Debug for ImportChecks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.issues() {
            None => f.write_str("ImportChecks(running)"),
            Some(issues) => write!(f, "ImportChecks({} issues)", issues.len()),
        }
    }
}

/// Two reports' checks are the same when they are one run (or neither has any).
impl PartialEq for ImportChecks {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl ImportChecks {
    fn shared(settled: Option<Settled>) -> (ImportChecks, Arc<Shared>) {
        let shared = Arc::new(Shared {
            serial: NEXT_RUN.fetch_add(1, Ordering::Relaxed),
            stop: crate::stop::Stop::new(),
            settled: Mutex::new(settled),
            done: Condvar::new(),
            wake: Mutex::new(None),
            after: Mutex::new(Vec::new()),
            progress: Mutex::new(Progress { stage: ImportCheckStage::Checking, done: 0, total: 0 }),
            deferred: Mutex::new(None),
        });
        (ImportChecks(Some(Arc::new(Handle(shared.clone())))), shared)
    }

    /// Checks that have ended, finding `issues` and healing `bodies`: for callers' tests, which
    /// cannot make a file whose part the check faults.
    #[doc(hidden)]
    pub fn ended_for_tests(issues: Vec<ImportIssue>, bodies: Vec<HealedBody>) -> ImportChecks {
        Self::ended(issues, bodies)
    }

    /// Checks that ended, finding `issues` and healing `bodies`, as a run that ended so does:
    /// an import kept with what its check found ([`super::store`]).
    pub(super) fn ended(issues: Vec<ImportIssue>, bodies: Vec<HealedBody>) -> ImportChecks {
        let heals = (!bodies.is_empty()).then(|| Arc::new(ImportHeals::new(bodies)));
        ImportChecks::shared(Some(Settled { issues: Arc::new(issues), stopped: false, heals })).0
    }

    /// Checks still running until the returned function ends them, finding `issues`: for
    /// callers' tests of what happens while an import's check runs.
    #[doc(hidden)]
    pub fn running_for_tests() -> (ImportChecks, impl FnOnce(Vec<ImportIssue>) + Send) {
        let (checks, shared) = ImportChecks::shared(None);
        (checks, move |issues: Vec<ImportIssue>| {
            // Cancelled is cancelled, as a real run's token leaves it: its findings are not kept.
            let stopped = shared.stop.is_stopped();
            shared.finish(Settled { issues: Arc::new(issues), stopped, heals: None })
        })
    }

    /// Keep every check run started from now on from ending until the returned guard is
    /// dropped: for callers' tests of what happens while an import's check still runs after the
    /// import has shown (a check of a few boxes otherwise ends at once).
    #[doc(hidden)]
    pub fn hold_open_for_tests() -> impl Drop {
        HOLD_OPEN.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start checking `jobs` on up to `workers` threads, under `over` too when given (a token
    /// that stops them with the caller's work). On a thread whose checks wait
    /// ([`Self::defer_on_this_thread`]: the browser's page) they are kept for it to run later,
    /// between frames ([`Self::run_deferred`]); with no threads otherwise (a browser worker, or
    /// none can start), they run here before this returns. No jobs: no run.
    pub(super) fn start(jobs: Vec<Job>, workers: usize, over: Option<crate::stop::Stop>) -> ImportChecks {
        if jobs.is_empty() {
            return ImportChecks::default();
        }
        let (checks, shared) = ImportChecks::shared(None);
        // Before the worker starts: the operations panel shows the check from the first frame.
        shared.begin(jobs.len());
        if DEFERS.with(std::cell::Cell::get) {
            *shared.deferred.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(Deferred { jobs, over, outcomes: Vec::new() }));
            let tick = TICKS.with(std::cell::Cell::get);
            DEFERRED.with(|d| d.borrow_mut().push((tick, Arc::downgrade(&shared))));
            return checks;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let jobs = Arc::new(jobs);
            let (jobs_t, shared_t, over_t) = (jobs.clone(), shared.clone(), over.clone());
            if crate::par::kernel_thread("step-checks").spawn(move || run(&shared_t, &jobs_t, workers, over_t)).is_err() {
                run(&shared, &jobs, workers, over);
            }
        }
        #[cfg(target_arch = "wasm32")]
        run(&shared, &jobs, workers, over);
        checks
    }

    /// From now on (`true`), the import checks this thread starts wait for it to run them: a
    /// window with no other thread to run them on (the browser's page) shows an import as soon as
    /// its parts are read, as the desktop does, and runs the check of them between its frames
    /// ([`Self::run_deferred`]). Anything that waits for them ([`Self::wait`],
    /// [`Self::wait_until`], [`Self::wait_heals`]) runs what is left there and then. Returns
    /// whether they waited before. A thread that never asks (the desktop's, the CLI's, a browser
    /// worker's) keeps running them as it did.
    pub fn defer_on_this_thread(defer: bool) -> bool {
        DEFERS.with(|d| d.replace(defer))
    }

    /// Run the import checks this thread deferred ([`Self::defer_on_this_thread`]), oldest first, a
    /// part at a time while `more` says so (one part at least): a window calls it once a frame.
    /// A run deferred since the last call is left for the next, so the frame in between draws the
    /// import before its checks begin. Whether any deferred run is left: the window asks for
    /// another frame then.
    pub fn run_deferred(mut more: impl FnMut() -> bool) -> bool {
        let tick = next_tick();
        loop {
            let next = DEFERRED.with(|d| {
                let mut d = d.borrow_mut();
                keep_deferred(&mut d);
                d.first().map(|(since, run)| (*since, run.upgrade()))
            });
            let Some((since, run)) = next else { return false };
            if since.saturating_add(1) >= tick {
                return true;
            }
            let Some(run) = run else { continue };
            if !run.run_deferred(&mut more) || !more() {
                return DEFERRED.with(|d| d.borrow().iter().any(|(_, run)| run.upgrade().is_some_and(|run| run.is_deferred())));
            }
        }
    }

    /// Keep the import checks this thread deferred waiting, in place of [`Self::run_deferred`] for a
    /// frame that has other work first: a window still opening a file a frame at a time, whose
    /// imports show only once the whole file is read. They begin from the second frame after the
    /// last such call, so the frame in between draws what the file opened. Whether any are left.
    pub fn hold_deferred() -> bool {
        let tick = next_tick();
        DEFERRED.with(|d| {
            let mut d = d.borrow_mut();
            keep_deferred(&mut d);
            for (since, _) in d.iter_mut() {
                *since = tick;
            }
            !d.is_empty()
        })
    }

    /// The checks ended stopped by a token: their list is not complete.
    pub fn stopped(&self) -> bool {
        self.0.as_ref().and_then(|h| h.0.settled()).is_some_and(|s| s.stopped)
    }

    /// No part was checked (none to check, or the report was read from a saved design).
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// The checks are still running.
    pub fn is_running(&self) -> bool {
        self.issues().is_none()
    }

    /// The run's number, for the operations panel's row key; `None` when there is no run.
    pub fn run_id(&self) -> Option<u64> {
        self.0.as_ref().map(|handle| handle.0.serial)
    }

    /// How far the checks are and which stage they are at, for a window's operations panel;
    /// `None` once they have ended (or when there is no run).
    pub fn progress(&self) -> Option<ImportCheckProgress> {
        self.0.as_ref()?.0.progress()
    }

    /// Ask the run to stop at its next check (the operations panel's Cancel): what it has not
    /// checked is left, no part is healed, and nothing it found is kept.
    pub fn cancel(&self) {
        if let Some(handle) = &self.0 {
            handle.0.stop.stop();
        }
    }

    /// The run was asked to stop and is finishing its current step.
    pub fn cancelling(&self) -> bool {
        self.0.as_ref().is_some_and(|handle| handle.0.stop.is_stopped())
    }

    /// Call `wake` once when the checks end, or at once if they have ended: a window asks for the
    /// one frame the result needs, instead of asking [`Self::is_running`] every frame while they
    /// run. A report with no run (nothing to check, or read from a saved design) wakes nothing.
    pub fn on_end(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        let Some(handle) = &self.0 else { return };
        if !handle.0.set_wake(wake.clone()) {
            wake();
        }
    }

    /// Run `f` once when the checks end, or at once if they have ended or there is no run, with
    /// how they ended. Unlike [`Self::on_end`] it takes no window's place (every `f` given runs),
    /// and `f` holds no copy of the run, so the run still stops when nobody holds the import.
    pub(super) fn after_end(&self, f: AfterEnd) {
        match &self.0 {
            Some(handle) => {
                if let Some(f) = handle.0.set_after(f) {
                    f(handle.0.settled().as_ref().map_or(Ended::Stopped, Ended::of));
                }
            }
            None => f(Ended::Found { issues: Arc::default(), heals: None }),
        }
    }

    /// What the checks found, `None` while they run: a `NeedsRepair` issue for each part a check
    /// fails or cannot run on, in the order the parts were read.
    pub fn issues(&self) -> Option<Arc<Vec<ImportIssue>>> {
        match &self.0 {
            None => Some(Arc::default()),
            // A stopped run keeps nothing it found, but it has ended: `Some` with no issues, not
            // `None`, which would still say it is running.
            Some(h) => h.0.settled().map(|s| if s.stopped { Arc::default() } else { s.issues }),
        }
    }

    /// The bodies whose parts the checks healed, once they have ended (`None` while they run,
    /// when a token stopped them, or when no part was healed).
    pub fn heals(&self) -> Option<Arc<ImportHeals>> {
        self.0.as_ref().and_then(|h| h.0.settled()).and_then(|s| s.heals)
    }

    /// [`Self::heals`], waiting for the checks to end.
    pub fn wait_heals(&self) -> Option<Arc<ImportHeals>> {
        self.0.as_ref().and_then(|h| h.0.wait().heals)
    }

    /// [`Self::issues`], waiting for the checks to end; `None` when a token stopped them.
    pub fn wait(&self) -> Option<Arc<Vec<ImportIssue>>> {
        match &self.0 {
            None => Some(Arc::default()),
            Some(h) => {
                let s = h.0.wait();
                (!s.stopped).then_some(s.issues)
            }
        }
    }

    /// Wait for the checks to end, polling `stop` (as well as this thread's stop token and watch)
    /// on a timed wait, so a caller that cancels returns [`ImportCheckWait::Stopped`] without
    /// cancelling a run other sessions share.
    pub fn wait_until(&self, mut stop: impl FnMut() -> bool) -> ImportCheckWait {
        match &self.0 {
            None => ImportCheckWait::Finished(Arc::default()),
            Some(h) => match h.0.wait_until(|| stop() || crate::stop::current().is_some_and(|s| s.is_stopped()) || crate::watch::cancelled()) {
                Some(s) if s.stopped => ImportCheckWait::Cancelled,
                Some(s) => ImportCheckWait::Finished(s.issues),
                None => ImportCheckWait::Stopped,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This thread's import checks wait for it while the guard lives
    /// ([`ImportChecks::defer_on_this_thread`]), as the browser's page's do.
    struct DeferredHere(bool);

    impl DeferredHere {
        fn on() -> DeferredHere {
            DeferredHere(ImportChecks::defer_on_this_thread(true))
        }
    }

    impl Drop for DeferredHere {
        fn drop(&mut self) {
            ImportChecks::defer_on_this_thread(self.0);
        }
    }

    /// A check of each of `n` sound boxes.
    fn jobs(n: u64) -> Vec<Job> {
        (0..n)
            .map(|item| {
                let body = crate::box_solid(solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::new(1.0, 2.0, 3.0)).unwrap();
                Job { item, part: "box".into(), what: "solid 'box'".into(), label: "solid 'box'".into(), body, times: 1 }
            })
            .collect()
    }

    /// The browser's page has no thread for an import's checks: they wait for it, and its frames
    /// run them, a part at a time, from the frame after the import shows. They find what a run on
    /// threads does.
    #[test]
    fn checks_that_wait_for_their_thread_run_between_frames() {
        let on_threads = ImportChecks::start(jobs(4), 2, None).wait().expect("ran");
        let _defer = DeferredHere::on();
        let checks = ImportChecks::start(jobs(4), 2, None);
        let done = |checks: &ImportChecks| checks.progress().map(|p| (p.done, p.total));
        assert_eq!(done(&checks), Some((0, 4)), "the operations panel shows it waiting");
        assert!(ImportChecks::run_deferred(|| true), "the frame the import shows in runs none of it");
        assert!(ImportChecks::hold_deferred() && ImportChecks::hold_deferred(), "frames that open a file first run none of it");
        assert!(ImportChecks::run_deferred(|| true), "nor the frame after them, which draws what they opened");
        assert_eq!(done(&checks), Some((0, 4)));
        for part in 1..4 {
            assert!(ImportChecks::run_deferred(|| false), "a frame out of time still runs one part");
            assert_eq!(done(&checks), Some((part, 4)));
        }
        assert!(!ImportChecks::run_deferred(|| false), "the frame that checks the last part ends the run");
        assert!(!checks.is_running());
        assert_eq!(checks.issues(), Some(on_threads), "the same as on threads");
    }

    /// Deferred checks have no thread to wait for: a waiter runs what is left of them there and
    /// then, and one that stops (by its closure or its own token) leaves the rest for the frames.
    /// A Cancel ends them stopped, and checks nobody holds any more are dropped without running.
    #[test]
    fn a_waiter_runs_deferred_checks_and_a_cancel_or_a_drop_ends_them() {
        let _defer = DeferredHere::on();
        let start = || ImportChecks::start(jobs(3), 2, None);
        let checks = start();
        assert_eq!(checks.wait_until(|| true), ImportCheckWait::Stopped, "a waiter stopped already runs nothing");
        assert_eq!(checks.progress().map(|p| p.done), Some(0));
        let mut asked = 0;
        let one_part = || {
            asked += 1;
            asked > 1
        };
        assert_eq!(checks.wait_until(one_part), ImportCheckWait::Stopped, "one part, then the waiter stops");
        assert_eq!(checks.progress().map(|p| p.done), Some(1), "the rest is left for the frames");
        // The waiter's closure never says stop: its token stops when the next part is done.
        let token = crate::stop::Stop::new();
        let stopper = token.clone();
        let mut asked = 0;
        let waited = token.within(|| {
            checks.wait_until(|| {
                asked += 1;
                if asked > 1 {
                    stopper.stop();
                }
                false
            })
        });
        assert_eq!(waited, ImportCheckWait::Stopped, "the waiter's own token stops it");
        assert_eq!(checks.progress().map(|p| p.done), Some(2));
        assert!(!checks.cancelling(), "the run goes on");
        assert_eq!(checks.wait(), Some(Arc::default()), "a waiter runs the rest");
        assert!(!ImportChecks::run_deferred(|| true) && !ImportChecks::run_deferred(|| true), "nothing is left for the frames");

        let cancelled = start();
        cancelled.cancel();
        assert_eq!(cancelled.wait(), None, "a cancelled run keeps nothing it found");
        assert!(cancelled.stopped());

        drop(start());
        assert!(!ImportChecks::run_deferred(|| true) && !ImportChecks::run_deferred(|| true), "checks nobody holds are not run");
    }

    /// The operations panel reads the stage without waiting, and its Cancel stops the run: the
    /// progress stays until the run ends.
    #[test]
    fn progress_names_the_stage_and_cancel_stops_the_run() {
        let (checks, shared) = ImportChecks::shared(None);
        assert_eq!(checks.progress(), Some(ImportCheckProgress { stage: ImportCheckStage::Checking, done: 0, total: 0, cancelled: false }));
        assert!(!checks.cancelling());
        checks.cancel();
        assert!(checks.cancelling());
        assert_eq!(checks.progress().map(|p| p.cancelled), Some(true));
        assert!(checks.is_running(), "the worker finishes its step first");
        shared.finish(Settled { issues: Arc::default(), stopped: true, heals: None });
        assert!(!checks.is_running());
        assert_eq!(checks.progress(), None, "an ended run has no progress");
    }
}
