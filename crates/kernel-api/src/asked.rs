//! The kernel asked first ([`active`]) and the count of operations that fell back to the kernel
//! we ship ([`fell_back`]): the one piece of state the router and the adapters share
//! (`docs/design/kernel-layer.md` §12, step 10).
//!
//! The router (`crates/kernel`'s `held_kernel`) chooses and registers the kernel; an adapter asks
//! it from inside its own operations (a body another kernel holds, met mid-operation), and an
//! adapter cannot depend on the router, which depends on it. So the slot lives here, beside the
//! interface both name, and holds nothing but the choice and the counts.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use crate::HeldKernel;
use crate::route::Route;

static REGISTERED: RwLock<Vec<Arc<dyn HeldKernel>>> = RwLock::new(Vec::new());

/// Which registered kernel each operation is asked of first ([`crate::route::Route`]).
static ROUTE: RwLock<Route> = RwLock::new(Route { first: None, ops: BTreeMap::new() });

static FALLBACKS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// The kernels the program may be switched to while it runs ([`offer`], [`switch`]), besides
/// solidcore.
static OFFERED: RwLock<Vec<Arc<dyn HeldKernel>>> = RwLock::new(Vec::new());

/// The kernels and route the program started with, kept by the first [`switch`] so
/// [`switch_to_start`] can go back to them.
#[allow(clippy::type_complexity)]
static START: RwLock<Option<(Vec<Arc<dyn HeldKernel>>, Route)>> = RwLock::new(None);

/// The kernel designs run on, each held to it alone ([`set_for_designs`]).
static DESIGNS: RwLock<Option<Arc<dyn HeldKernel>>> = RwLock::new(None);

thread_local! {
    static SCOPED_DESIGNS: RefCell<Option<WorkKernel>> = const { RefCell::new(None) };
    static SCOPED: RefCell<Option<Arc<dyn HeldKernel>>> = const { RefCell::new(None) };
    static BYPASSED: Cell<bool> = const { Cell::new(false) };
    static SCOPED_FALLBACK: Cell<Option<Fallback>> = const { Cell::new(None) };
    static WORK: RefCell<Option<WorkKernel>> = const { RefCell::new(None) };
    static CROSSING: Cell<bool> = const { Cell::new(false) };
    static NOTES: RefCell<Option<Notes>> = const { RefCell::new(None) };
}

/// Where the kernels' notes of a piece of work are gathered ([`noting`]), from all its threads.
type Notes = Arc<std::sync::Mutex<Vec<crate::Note>>>;

/// The one kernel a piece of work runs on ([`WorkKernel::run`]), whatever the program's route
/// says: solidcore, or a kernel the program has. Two designs open side by side can each run on
/// their own.
///
/// What the router asks that kernel for, it makes or refuses: solidcore does not answer in its
/// place ([`Fallback::Refuse`]). Two things are still solidcore's: an operation the router does
/// not ask any kernel for, and one it only offers a kernel, where solidcore's way is the designed
/// one (a raised band the kernel does not take is built from solidcore's form of the body).
#[derive(Clone, Debug, Default)]
pub struct WorkKernel(Option<Arc<dyn HeldKernel>>);

// A design holds one, and work on a design is caught when it panics. A kernel is asked by many
// threads at once and the router catches a panic in each ask, so what a panic leaves of one is what
// the next ask finds with or without a design.
impl std::panic::UnwindSafe for WorkKernel {}
impl std::panic::RefUnwindSafe for WorkKernel {}

impl WorkKernel {
    /// Solidcore alone: no other kernel is asked.
    #[must_use]
    pub fn solidcore() -> WorkKernel {
        WorkKernel(None)
    }

    /// `kernel` alone.
    #[must_use]
    pub fn only(kernel: Arc<dyn HeldKernel>) -> WorkKernel {
        WorkKernel(Some(kernel))
    }

    /// The kernel called `name`: solidcore, or one this program offers ([`offer`]).
    ///
    /// # Errors
    /// The program has no kernel of that name.
    pub fn named(name: &str) -> Result<WorkKernel, String> {
        let name = name.trim();
        if name == crate::route::SOLIDCORE {
            return Ok(WorkKernel::solidcore());
        }
        offered_kernel(name).map(WorkKernel::only).ok_or_else(|| format!("no kernel {name} (this program has {:?} besides solidcore)", offered()))
    }

    /// The kernel's name.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.0.as_ref().map_or(crate::route::SOLIDCORE, |k| k.backend().0)
    }

    /// The version the kernel gives; `None` for one that gives none, and for solidcore.
    #[must_use]
    pub fn version(&self) -> Option<String> {
        self.0.as_ref().and_then(|k| k.version())
    }

    /// `f` run on this kernel, on this thread and on the worker threads the kernel's helpers start
    /// for it ([`ThreadKernels`]). A kernel or a fallback the caller set on the thread ([`with`],
    /// [`with_fallback`]) does not reach into it; inside a kernel's own work ([`bypassed`]) no
    /// kernel is asked here either. The thread's earlier choice comes back after, even when `f`
    /// panics.
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        ThreadKernels { work: Some(self.clone()), scoped: None, fallback: None, crossing: false, ..ThreadKernels::kept() }.within(f)
    }
}

/// Which kernels one thread asks ([`thread_kernels`]): what [`WorkKernel::run`], [`with`],
/// [`bypassed`] and [`with_fallback`] set on it. A helper that hands work to other threads runs
/// it there [`within`](ThreadKernels::within) the caller's, or those threads would ask the
/// program's kernels instead.
#[derive(Clone, Debug, Default)]
pub struct ThreadKernels {
    work: Option<WorkKernel>,
    scoped: Option<Arc<dyn HeldKernel>>,
    bypassed: bool,
    fallback: Option<Fallback>,
    crossing: bool,
    notes: Option<Notes>,
}

/// This thread's [`ThreadKernels`], to run work under on another thread.
#[must_use]
pub fn thread_kernels() -> ThreadKernels {
    ThreadKernels {
        work: work(),
        scoped: SCOPED.with(|s| s.borrow().clone()),
        bypassed: BYPASSED.with(Cell::get),
        fallback: SCOPED_FALLBACK.with(Cell::get),
        crossing: CROSSING.with(Cell::get),
        notes: NOTES.with(|n| n.borrow().clone()),
    }
}

impl ThreadKernels {
    /// What of this thread's a run on another kernel ([`WorkKernel::run`]) keeps.
    fn kept() -> ThreadKernels {
        let ThreadKernels { bypassed, notes, .. } = thread_kernels();
        ThreadKernels { bypassed, notes, ..ThreadKernels::default() }
    }

    /// Makes these this thread's own, and gives those it had.
    fn set(self) -> ThreadKernels {
        ThreadKernels {
            work: WORK.with(|w| w.replace(self.work)),
            scoped: SCOPED.with(|s| s.replace(self.scoped)),
            bypassed: BYPASSED.with(|b| b.replace(self.bypassed)),
            fallback: SCOPED_FALLBACK.with(|s| s.replace(self.fallback)),
            crossing: CROSSING.with(|c| c.replace(self.crossing)),
            notes: NOTES.with(|n| n.replace(self.notes)),
        }
    }

    /// `f` run with these as this thread's kernels. The thread's own come back after, even when
    /// `f` panics.
    pub fn within<R>(&self, f: impl FnOnce() -> R) -> R {
        struct Restore(ThreadKernels);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::mem::take(&mut self.0).set();
            }
        }
        let _restore = Restore(self.clone().set());
        f()
    }
}

/// `f` run, with what the kernels said of the bodies they made in it ([`noted`]), in the order they
/// said it and each only once. An inner call takes the notes of its own part: the caller of that
/// part keeps those of the bodies it keeps ([`noted`] again), and lets the others go.
pub fn noting<R>(f: impl FnOnce() -> R) -> (R, Vec<crate::Note>) {
    let notes = Notes::default();
    let made = ThreadKernels { notes: Some(notes.clone()), ..thread_kernels() }.within(f);
    let mut said: Vec<crate::Note> = Vec::new();
    for note in std::mem::take(&mut *notes.lock().unwrap_or_else(PoisonError::into_inner)) {
        if !said.contains(&note) {
            said.push(note);
        }
    }
    (made, said)
}

/// Gives `notes` to the work under way ([`noting`]); outside any they are let go.
pub fn noted(notes: Vec<crate::Note>) {
    if let Some(said) = NOTES.with(|n| n.borrow().clone()) {
        said.lock().unwrap_or_else(PoisonError::into_inner).extend(notes);
    }
}

/// `f` run as another attempt at the work under way. Where its outcome is `kept`, its notes stand in the
/// place of all that were said before it ([`noted`]), of bodies nobody keeps; else its own are let go.
pub fn instead<R>(f: impl FnOnce() -> R, kept: impl FnOnce(&R) -> bool) -> R {
    let (made, said) = noting(f);
    if let Some(before) = NOTES.with(|n| n.borrow().clone()).filter(|_| kept(&made)) {
        *before.lock().unwrap_or_else(PoisonError::into_inner) = said;
    }
    made
}

/// `f` run where bodies of two kernels may meet in one operation, as the kernel of the work takes
/// the other's in. Work on one kernel ([`WorkKernel::run`]) refuses that everywhere else. Each
/// place that calls this is a crossing by design; it says there which bodies cross and why.
pub fn crossing<R>(f: impl FnOnce() -> R) -> R {
    ThreadKernels { crossing: true, ..thread_kernels() }.within(f)
}

/// Whether bodies of two kernels may meet in one operation here ([`crossing`]).
pub fn may_cross() -> bool {
    CROSSING.with(Cell::get)
}

/// The one kernel this thread's operations are held to: its work's ([`WorkKernel::run`]). `None`
/// where the program's route decides, where a caller named a kernel ([`with`]), and inside a
/// kernel's own work ([`bypassed`]).
pub fn held_to() -> Option<WorkKernel> {
    if BYPASSED.with(Cell::get) || SCOPED.with(|s| s.borrow().is_some()) {
        return None;
    }
    work()
}

/// `f` run on the program's own kernels, also inside work that runs on one of its own
/// ([`WorkKernel::run`]).
pub fn on_the_programs<R>(f: impl FnOnce() -> R) -> R {
    ThreadKernels { work: None, crossing: false, ..thread_kernels() }.within(f)
}

/// `f` to be run on another thread, on the kernels this one asks now ([`thread_kernels`]).
pub fn carrying<R>(f: impl FnOnce() -> R) -> impl FnOnce() -> R {
    let kernels = thread_kernels();
    move || kernels.within(f)
}

/// The kernel this thread's work runs on ([`WorkKernel::run`]); `None` where the program's route
/// decides.
pub fn work() -> Option<WorkKernel> {
    WORK.with(|w| w.borrow().clone())
}

/// Registers `kernel` for the whole program and asks it first for every operation it takes
/// (the route `SOLIDCRAFT_KERNEL=<it>`). The composition root calls this, or [`install`], once,
/// at start, through the router.
pub fn register(kernel: Arc<dyn HeldKernel>) {
    let route = Route::first(Some(kernel.backend().0));
    install(vec![kernel], route);
}

/// Registers `kernels` for the whole program and asks each operation of the one `route` names
/// for it ([`Route::kernel_for`]). A kernel the route names that is not among `kernels` is
/// never asked: its operations run on solidcore (the router logs that when it builds the route).
pub fn install(kernels: Vec<Arc<dyn HeldKernel>>, route: Route) {
    *REGISTERED.write().unwrap_or_else(PoisonError::into_inner) = kernels;
    *ROUTE.write().unwrap_or_else(PoisonError::into_inner) = route;
}

/// Offers `kernels` (each by its own name) as the ones the program may be switched to while it
/// runs ([`switch`]): the composition root offers every kernel the binary has, registered by it
/// or compiled in, whichever the route asks first at start. Solidcore is always one; it is not
/// in the list.
pub fn offer(kernels: Vec<Arc<dyn HeldKernel>>) {
    *OFFERED.write().unwrap_or_else(PoisonError::into_inner) = kernels;
}

/// Sets the kernel a design runs on, alone ([`WorkKernel::run`]), when it opens and can be built on
/// it whole ([`for_designs`]). The composition root calls this once, at start. No build we ship does:
/// every design then runs on the program's kernels, as ever.
pub fn set_for_designs(kernel: Option<Arc<dyn HeldKernel>>) {
    *DESIGNS.write().unwrap_or_else(PoisonError::into_inner) = kernel;
}

/// The kernel a design is to run on alone: the one [`with_for_designs`] set on this thread, else the
/// program's ([`set_for_designs`]). `None` where designs run on the program's route.
pub fn for_designs() -> Option<WorkKernel> {
    if let Some(scoped) = SCOPED_DESIGNS.with(|d| d.borrow().clone()) {
        return Some(scoped);
    }
    DESIGNS.read().unwrap_or_else(PoisonError::into_inner).clone().map(WorkKernel::only)
}

/// `f` run with designs opened on this thread to run on `kernel`, whatever the program's: for a test.
/// The thread's earlier choice comes back after, even when `f` panics.
pub fn with_for_designs<R>(kernel: Arc<dyn HeldKernel>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<WorkKernel>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            SCOPED_DESIGNS.with(|d| *d.borrow_mut() = before);
        }
    }
    let _restore = Restore(SCOPED_DESIGNS.with(|d| d.borrow_mut().replace(WorkKernel::only(kernel))));
    f()
}

/// The names of the kernels the program may be switched to ([`offer`]), solidcore not among
/// them: none in the builds we ship.
pub fn offered() -> Vec<&'static str> {
    OFFERED.read().unwrap_or_else(PoisonError::into_inner).iter().map(|k| k.backend().0).collect()
}

/// The kernel called `name` among those offered ([`offer`]).
fn offered_kernel(name: &str) -> Option<Arc<dyn HeldKernel>> {
    OFFERED.read().unwrap_or_else(PoisonError::into_inner).iter().find(|k| k.backend().0 == name).cloned()
}

/// Switches the program to the offered kernel `name`: every operation from now on is asked of
/// it first, and what it does not take runs on solidcore as before ([`register`]). `None`, an
/// empty name or `solidcore` switches back to solidcore alone (no kernel asked). The bodies
/// already made stay whose they are: a design is built again to move to the new kernel. An
/// error names a kernel the program was not offered, and changes nothing.
pub fn switch(name: Option<&str>) -> Result<(), String> {
    {
        let mut start = START.write().unwrap_or_else(PoisonError::into_inner);
        if start.is_none() {
            *start = Some((REGISTERED.read().unwrap_or_else(PoisonError::into_inner).clone(), program_route()));
        }
    }
    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty() && *n != crate::route::SOLIDCORE) else {
        install(Vec::new(), Route::default());
        return Ok(());
    };
    match offered_kernel(name) {
        Some(kernel) => {
            register(kernel);
            Ok(())
        }
        None => Err(format!("no kernel {name} to switch to (this program has {:?} besides solidcore)", offered())),
    }
}

/// Switches the program back to the kernels and route it started with (the composition root's
/// [`install`] or [`register`]: a `--kernel` or `--kernel-route` choice), as they were before
/// the first [`switch`]. `false`, changing nothing, when no switch was made or the program runs
/// them already; `true` when it switched, and a design is built again to move back.
pub fn switch_to_start() -> bool {
    let Some((kernels, start)) = START.read().unwrap_or_else(PoisonError::into_inner).clone() else { return false };
    let names = |ks: &[Arc<dyn HeldKernel>]| ks.iter().map(|k| k.backend().0).collect::<Vec<_>>();
    let same = program_route() == start && names(&REGISTERED.read().unwrap_or_else(PoisonError::into_inner)) == names(&kernels);
    if !same {
        install(kernels, start);
    }
    !same
}

/// The kernel asked first for every operation with no route of its own, by name: this thread's
/// work's ([`WorkKernel::run`]), else the program's. `None` while solidcore runs them
/// ([`switch`], [`install`]).
pub fn first() -> Option<String> {
    route().first
}

/// The route this thread's work runs on: its one kernel for everything ([`WorkKernel::run`]),
/// else the program's ([`install`]), all solidcore unless the composition root set one.
pub fn route() -> Route {
    work().map_or_else(program_route, |w| Route::first(Some(w.name())))
}

/// The route of this thread's work ([`route`]) as a cache kept on disk names it: `route:*=other`,
/// with ` alone` where the work runs on that kernel and no other ([`WorkKernel::run`]), since on the
/// program's route solidcore may have helped out. `None` where solidcore makes everything, whichever
/// of the two it is.
pub fn route_for_a_cache() -> Option<String> {
    cache_words(&route().spelling(), work().is_some())
}

fn cache_words(spelling: &std::collections::BTreeMap<String, String>, alone: bool) -> Option<String> {
    let spelled: Vec<String> = spelling.iter().map(|(op, k)| format!("{op}={k}")).collect();
    (!spelled.is_empty()).then(|| format!("route:{}{}", spelled.join(","), if alone { " alone" } else { "" }))
}

/// The program's own route ([`install`]), whatever this thread's work runs on.
fn program_route() -> Route {
    ROUTE.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// `f` run with `kernel` asked first on this thread only, whatever is registered: for a test, or
/// work that compares kernels side by side. The thread's earlier choice comes back after, even
/// when `f` panics.
pub fn with<R>(kernel: Arc<dyn HeldKernel>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<dyn HeldKernel>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            SCOPED.with(|s| *s.borrow_mut() = before);
        }
    }
    let _restore = Restore(SCOPED.with(|s| s.borrow_mut().replace(kernel)));
    f()
}

/// `f` run with no kernel asked first on this thread, whatever is registered or [`with`] set:
/// for a kernel built on the shipped kernel's own operations (the loopback) to run one without
/// being asked for it again. The thread's earlier state comes back after, even when `f` panics.
pub fn bypassed<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            BYPASSED.with(|b| b.set(before));
        }
    }
    let _restore = Restore(BYPASSED.with(|b| b.replace(true)));
    f()
}

/// The kernel asked first on this thread for an operation the route names no kernel for: none
/// while [`bypassed`], else the one [`with`] set, else the route's first ([`active_for`]).
pub fn active() -> Option<Arc<dyn HeldKernel>> {
    active_for("")
}

/// The kernel asked first on this thread for operation `op` (as [`crate::OpKind::name`] spells
/// it, or the router's own name for an operation with none): none while [`bypassed`], else the
/// one [`with`] set, else the one its work runs on ([`WorkKernel::run`]), else the registered
/// kernel the route names for `op`.
pub fn active_for(op: &str) -> Option<Arc<dyn HeldKernel>> {
    if BYPASSED.with(Cell::get) {
        return None;
    }
    if let Some(scoped) = SCOPED.with(|s| s.borrow().clone()) {
        return Some(scoped);
    }
    if let Some(work) = work() {
        return work.0;
    }
    let name = ROUTE.read().unwrap_or_else(PoisonError::into_inner).kernel_for(op).map(str::to_owned)?;
    REGISTERED.read().unwrap_or_else(PoisonError::into_inner).iter().find(|k| k.backend().0 == name).cloned()
}

/// Whether a kernel named `backend` is asked first on this thread for any operation: the one
/// [`with`] set, the one its work runs on ([`WorkKernel::run`]), or a registered kernel the route
/// names (never while [`bypassed`]). A body that
/// kernel holds may be operated on by it; which operations, [`active_for`] says.
pub fn asks(backend: crate::BackendId) -> bool {
    if BYPASSED.with(Cell::get) {
        return false;
    }
    if let Some(scoped) = SCOPED.with(|s| s.borrow().clone()) {
        return scoped.backend() == backend;
    }
    if let Some(work) = work() {
        return work.0.is_some_and(|k| k.backend() == backend);
    }
    let routed = ROUTE.read().unwrap_or_else(PoisonError::into_inner).kernels().contains(&backend.0);
    routed && REGISTERED.read().unwrap_or_else(PoisonError::into_inner).iter().any(|k| k.backend() == backend)
}

/// The kernel this thread's work runs on ([`WorkKernel::run`]; `None` for solidcore), else the one
/// registered for the whole program and asked first ([`register`], [`install`]: the route's
/// first, else the first kernel it routes any operation to), whatever a thread set with
/// [`with`]: what a report records.
pub fn registered() -> Option<Arc<dyn HeldKernel>> {
    if let Some(work) = work() {
        return work.0;
    }
    let first = ROUTE.read().unwrap_or_else(PoisonError::into_inner).first.clone();
    let all = REGISTERED.read().unwrap_or_else(PoisonError::into_inner);
    first.as_deref().and_then(|f| all.iter().find(|k| k.backend().0 == f)).or(all.first()).cloned()
}

/// Counts one fallback to the kernel we ship, by what it was: an operation the active kernel did
/// not take, or the shipped kernel's own operation reading the record of a body another kernel
/// holds. True for the first of its kind, which the caller logs; [`fallbacks`] reports all.
pub fn fell_back(what: &str) -> bool {
    let mut all = FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner);
    let count = all.entry(what.to_owned()).or_insert(0);
    *count += 1;
    *count == 1
}

/// What happens to an operation the route sends to a kernel that does not make it: it declines
/// it, fails, or does not hold its operands ([`set_fallback`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fallback {
    /// Solidcore runs it and the user gets solidcore's answer, counted ([`fell_back`]): what
    /// every build does unless a measurement asks otherwise.
    #[default]
    Solidcore,
    /// The operation is refused, naming the kernel and why, instead of answered by solidcore:
    /// a measurement of what the kernel itself makes (`SOLIDCRAFT_KERNEL_FALLBACK=refuse`).
    Refuse,
}

static REFUSE: AtomicBool = AtomicBool::new(false);

/// Sets what happens to an operation the routed kernel does not make, for the whole program
/// ([`Fallback`]). The composition root calls this once, at start, with the route.
pub fn set_fallback(fallback: Fallback) {
    REFUSE.store(fallback == Fallback::Refuse, Ordering::Relaxed);
}

/// What happens to an operation the routed kernel does not make on this thread: what
/// [`with_fallback`] set, else refused where the thread's work runs on one kernel
/// ([`WorkKernel::run`]), else the program's ([`set_fallback`]).
pub fn fallback() -> Fallback {
    if let Some(scoped) = SCOPED_FALLBACK.with(Cell::get) {
        return scoped;
    }
    if WORK.with(|w| w.borrow().is_some()) {
        return Fallback::Refuse;
    }
    if REFUSE.load(Ordering::Relaxed) { Fallback::Refuse } else { Fallback::Solidcore }
}

/// `f` run with `fallback` on this thread only, whatever the program's: for a test, or a
/// measurement beside other work. The thread's earlier policy comes back after, even when `f`
/// panics.
pub fn with_fallback<R>(fallback: Fallback, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Fallback>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            SCOPED_FALLBACK.with(|s| s.set(before));
        }
    }
    let _restore = Restore(SCOPED_FALLBACK.with(|s| s.replace(Some(fallback))));
    f()
}

/// What a kernel the route asked did with an operation ([`counted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It made the result.
    Made,
    /// It does not take the operation (or these operands): solidcore ran it.
    Declined,
    /// It failed or panicked: solidcore ran it.
    Failed,
    /// It was not asked: an operand is not its body (solidcore's, or another kernel's) and it
    /// did not import it, so solidcore ran it.
    NotHeld,
    /// An operand was not its body, and it imported it ([`crate::HeldKernel::import`]) to be
    /// asked: once per body and kernel, counted against the operation that first needed it.
    Imported,
}

/// Per operation and kernel, how often it was asked and what came of it ([`counts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub made: u64,
    pub declined: u64,
    pub failed: u64,
    /// Of those failed, the ones solidcore's rerun refused too ([`refused_too`]): a refusal
    /// both kernels make, so no fallback.
    pub refused_too: u64,
    /// Routed to the kernel, but an operand was not its body.
    pub not_held: u64,
    /// Operands the kernel imported to be asked for the operation ([`Outcome::Imported`]).
    pub imported: u64,
    /// The time those imports took, in nanoseconds ([`import_took`]).
    pub import_nanos: u64,
}

static COUNTS: Mutex<BTreeMap<(String, String), Counts>> = Mutex::new(BTreeMap::new());

/// Counts one ask of `kernel` for operation `op` and its outcome.
pub fn counted(op: &str, kernel: &str, outcome: Outcome) {
    counted_with(op, kernel, outcome, None);
}

/// [`counted`], with the router's words for why solidcore ran it (`does not take it`,
/// `failed (<error>)`, `does not hold its operand (<why>)`), for the op sink ([`OpEvent::reason`]).
pub fn counted_with(op: &str, kernel: &str, outcome: Outcome, reason: Option<&str>) {
    {
        let mut all = COUNTS.lock().unwrap_or_else(PoisonError::into_inner);
        let c = all.entry((op.to_owned(), kernel.to_owned())).or_default();
        match outcome {
            Outcome::Made => c.made += 1,
            Outcome::Declined => c.declined += 1,
            Outcome::Failed => c.failed += 1,
            Outcome::NotHeld => c.not_held += 1,
            Outcome::Imported => c.imported += 1,
        }
    }
    if let Some(sink) = OP_SINK.get() {
        // Taken out first, so a sink that opens a feature scope itself does not meet the borrow.
        let feature = FEATURE.with(|f| f.borrow().clone());
        sink(&OpEvent { feature: feature.as_deref(), op, kernel, outcome, reason });
    }
}

/// One operation the route asked of a registered kernel and what came of it, as the op sink
/// receives it ([`set_op_sink`]), the moment it is counted ([`counted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpEvent<'a> {
    /// The feature being built on this thread when it was asked ([`feature_scope`]), if any. Work
    /// a feature hands to other threads is reported without one. It is the user's own name for
    /// the feature: a sink that reports anything off the machine leaves it out.
    pub feature: Option<&'a str>,
    /// The operation, as the counts name it (`fillet`, `boolean`, `join pieces`).
    pub op: &'a str,
    /// The kernel asked, by name.
    pub kernel: &'a str,
    /// What it did: made it, or solidcore ran it and why ([`Outcome`]).
    pub outcome: Outcome,
    /// When solidcore ran it, the router's words for why: `does not take it`, `failed (<error>)`,
    /// `does not hold its operand (<why>)`. `None` when the kernel made it, or for a count with no
    /// words ([`counted`]).
    pub reason: Option<&'a str>,
}

/// Where each operation asked of a registered kernel is reported ([`set_op_sink`]).
pub type OpSink = Box<dyn Fn(&OpEvent<'_>) + Send + Sync>;

static OP_SINK: OnceLock<OpSink> = OnceLock::new();

thread_local! {
    static FEATURE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Reports every operation asked of a registered kernel to `sink` from now on, with the feature
/// it was asked for: for a composition root that keeps a log of which kernel made what (writing
/// it is the sink's business; nothing in the tree writes one). Set once per program: a second
/// sink is refused.
///
/// A sink only listens: it never marks a feature itself (the feature's build opens the
/// [`feature_scope`]). [`OpEvent::feature`] is the user's own name for the feature, so a sink
/// that reports anything off the machine (problem reports, usage statistics) drops it.
///
/// # Errors
/// A sink was set already.
pub fn set_op_sink(sink: OpSink) -> Result<(), String> {
    OP_SINK.set(sink).map_err(|_| "an operation sink is set already".to_owned())
}

/// The feature named `name` is being built on this thread until the returned guard drops: the
/// operations asked meanwhile are reported with it ([`OpEvent::feature`]). Nothing is kept when no
/// op sink is set ([`set_op_sink`]), so a build without one pays nothing for it.
pub fn feature_scope(name: &str) -> FeatureScope {
    if OP_SINK.get().is_none() {
        return FeatureScope(None);
    }
    FeatureScope(Some(FEATURE.with(|f| f.borrow_mut().replace(name.to_owned()))))
}

/// The feature reported before a [`feature_scope`], back when the scope ends, even when the
/// feature's build panics.
#[must_use = "the feature is reported only while the scope lives"]
pub struct FeatureScope(Option<Option<String>>);

impl Drop for FeatureScope {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            FEATURE.with(|f| *f.borrow_mut() = before);
        }
    }
}

/// An operation `op` the kernel `kernel` failed whose rerun on solidcore was refused as well:
/// both refuse it, so it is a refusal, not a fallback. The fallback counted when the kernel
/// failed (`fallback`, [`fell_back`]) is taken back, and the failure counted as refused by
/// solidcore too ([`Counts::refused_too`]).
pub fn refused_too(op: &str, kernel: &str, fallback: &str) {
    {
        let mut all = FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = all.get_mut(fallback) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                all.remove(fallback);
            }
        }
    }
    let mut all = COUNTS.lock().unwrap_or_else(PoisonError::into_inner);
    all.entry((op.to_owned(), kernel.to_owned())).or_default().refused_too += 1;
}

/// Adds the time one import of an operand of `op` into `kernel` took ([`Counts::import_nanos`]):
/// what exchanging bodies into a kernel the route asks costs a run.
pub fn import_took(op: &str, kernel: &str, took: std::time::Duration) {
    let mut all = COUNTS.lock().unwrap_or_else(PoisonError::into_inner);
    let c = all.entry((op.to_owned(), kernel.to_owned())).or_default();
    c.import_nanos = c.import_nanos.saturating_add(u64::try_from(took.as_nanos()).unwrap_or(u64::MAX));
}

/// Every ask since the program started, by (operation, kernel): what a run on a route reports,
/// so the comparison table reads how much of each operation the kernel took.
pub fn counts() -> Vec<((String, String), Counts)> {
    COUNTS.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(k, c)| (k.clone(), *c)).collect()
}

/// Every fallback since the program started ([`fell_back`]), by kind, with how many times: what
/// a run with another kernel registered reports, so no operation falls back unseen.
pub fn fallbacks() -> Vec<(String, u64)> {
    FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(k, &n)| (k.clone(), n)).collect()
}

/// Held by every test in this crate that reads or installs the program's route: the route is the
/// process's, and tests run side by side on other threads.
#[cfg(test)]
pub(crate) fn routing() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BackendId;

    #[derive(Debug)]
    struct Named(&'static str);

    impl HeldKernel for Named {
        fn backend(&self) -> BackendId {
            BackendId(self.0)
        }
    }

    fn active_name() -> Option<&'static str> {
        active().map(|k| k.backend().0)
    }

    /// The notes of a piece of work are gathered from its threads and from a run on another kernel
    /// inside it, each once. An inner gathering takes its own part's; outside any they go nowhere.
    #[test]
    fn notes_reach_the_work_that_asked_for_them() {
        let note = |text: &str| crate::Note { text: text.into(), at: Vec::new() };
        let (inner, said) = noting(|| {
            noted(vec![note("a"), note("b")]);
            WorkKernel::solidcore().run(|| noted(vec![note("a"), note("c")]));
            std::thread::scope(|s| {
                s.spawn(carrying(|| noted(vec![note("d")])));
            });
            noting(|| noted(vec![note("e")])).1
        });
        assert_eq!(inner, [note("e")]);
        assert_eq!(said, ["a", "b", "c", "d"].map(note));
        noted(vec![note("f")]);
        assert_eq!(noting(|| ()).1, []);
    }

    /// Of two attempts only the one that is kept says something about the result.
    #[test]
    fn an_attempt_that_is_kept_takes_the_notes_of_the_one_before() {
        let note = |text: &str| crate::Note { text: text.into(), at: Vec::new() };
        let after = |kept: bool| {
            let work = || {
                noted(vec![note("first")]);
                instead(|| noted(vec![note("again")]), |()| kept);
                noted(vec![note("after")]);
            };
            noting(work).1
        };
        assert_eq!(after(true), ["again", "after"].map(note));
        assert_eq!(after(false), ["first", "after"].map(note));
    }

    /// A scoped kernel is asked on its thread only while `with` runs, and `bypassed` asks none,
    /// both restoring the earlier state after.
    #[test]
    fn scoped_and_bypassed_restore_the_earlier_choice() {
        let _routing = routing();
        assert_eq!(active_name(), None);
        with(Arc::new(Named("probe")), || {
            assert_eq!(active_name(), Some("probe"));
            bypassed(|| assert_eq!(active_name(), None));
            assert_eq!(active_name(), Some("probe"));
            with(Arc::new(Named("inner")), || assert_eq!(active_name(), Some("inner")));
            assert_eq!(active_name(), Some("probe"));
        });
        assert_eq!(active_name(), None);
    }

    /// The program switches to an offered kernel and back to solidcore while it runs: each
    /// operation is then asked of that kernel first, or of none. A kernel it was not offered is
    /// refused and changes nothing.
    #[test]
    fn the_program_switches_between_solidcore_and_an_offered_kernel() {
        let _routing = routing();
        offer(vec![Arc::new(Named("alt"))]);
        assert_eq!(offered(), ["alt"]);
        let asked = || active_for("fillet").map(|k| k.backend().0);
        switch(Some("alt")).unwrap();
        assert_eq!((first().as_deref(), asked()), (Some("alt"), Some("alt")));
        assert!(switch(Some("missing")).unwrap_err().contains("no kernel missing"));
        assert_eq!(asked(), Some("alt"), "a refused switch changes nothing");
        switch(Some(" solidcore ")).unwrap();
        assert_eq!((first(), asked()), (None, None));
        switch(Some("alt")).unwrap();
        switch(None).unwrap();
        assert_eq!((first(), asked()), (None, None));
        assert!(route().is_all_solidcore());
        offer(Vec::new());
    }

    /// An empty Kernel preference goes back to the kernel the program started with: the first
    /// switch keeps the start-up kernels and route, and switching back to them says it did once.
    #[test]
    fn the_program_switches_back_to_the_kernel_it_started_with() {
        let _routing = routing();
        *START.write().unwrap() = None;
        assert!(!switch_to_start(), "no switch made: nothing to go back to");
        install(vec![Arc::new(Named("start"))], Route::first(Some("start")));
        offer(vec![Arc::new(Named("alt"))]);
        let asked = || active_for("fillet").map(|k| k.backend().0);
        switch(Some("alt")).unwrap();
        switch(Some("solidcore")).unwrap();
        assert_eq!(asked(), None);
        assert!(switch_to_start());
        assert_eq!((first().as_deref(), asked()), (Some("start"), Some("start")));
        assert!(!switch_to_start(), "already there");
        offer(Vec::new());
        install(Vec::new(), Route::default());
        *START.write().unwrap() = None;
    }

    /// What this thread's kernel choice answers: who is asked for a fillet, the route's first, the
    /// kernel a report names, and whether solidcore may answer instead.
    fn chosen() -> (Option<&'static str>, Option<String>, Option<&'static str>, Fallback) {
        (active_for("fillet").map(|k| k.backend().0), first(), registered().map(|k| k.backend().0), fallback())
    }

    /// Work on one kernel asks that kernel alone, whatever the program's route: for every
    /// operation, with no solidcore in its place. Work on solidcore asks no other. The program's
    /// own choice stands outside it, also after a panic.
    #[test]
    fn work_runs_on_its_own_kernel_whatever_the_programs_route() {
        let _routing = routing();
        let (route_of_program, _) = Route::parse("*=alt,boolean=solidcore");
        install(vec![Arc::new(Named("alt"))], route_of_program.clone());
        let program = (Some("alt"), Some("alt".to_owned()), Some("alt"), Fallback::Solidcore);
        assert_eq!(chosen(), program);
        let probe = WorkKernel::only(Arc::new(Named("probe")));
        probe.run(|| {
            assert_eq!(chosen(), (Some("probe"), Some("probe".to_owned()), Some("probe"), Fallback::Refuse));
            assert_eq!(active_for("boolean").map(|k| k.backend().0), Some("probe"), "the program's pin is not the work's");
            assert!(asks(BackendId("probe")) && !asks(BackendId("alt")));
            WorkKernel::solidcore().run(|| {
                assert_eq!(chosen(), (None, None, None, Fallback::Refuse));
                assert!(!asks(BackendId("probe")) && !asks(BackendId("alt")) && route().is_all_solidcore());
            });
            assert_eq!(chosen().0, Some("probe"), "the outer work's kernel is back");
            assert_eq!(on_the_programs(chosen), program, "the program's own, inside the work too");
            bypassed(|| assert_eq!(active_name(), None, "a kernel's own work is not asked for again"));
            with(Arc::new(Named("inner")), || assert_eq!(active_name(), Some("inner")));
            with_fallback(Fallback::Solidcore, || assert_eq!(fallback(), Fallback::Solidcore));
        });
        assert_eq!(chosen(), program);
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| probe.run(|| panic!("the work failed"))));
        assert!(failed.is_err());
        assert_eq!((chosen(), route()), (program, route_of_program));
        install(Vec::new(), Route::default());
    }

    /// A cache names the kernel asked first, or the operations sent to one, and tells work on that
    /// kernel alone from the program's route, where solidcore may have helped out. All on solidcore
    /// has no name, for a piece of work as for the program.
    #[test]
    fn a_cache_tells_work_on_one_kernel_from_the_programs_route_to_it() {
        let _routing = routing();
        assert_eq!(route_for_a_cache(), None);
        WorkKernel::solidcore().run(|| assert_eq!(route_for_a_cache(), None));
        register(Arc::new(Named("alt")));
        assert_eq!(route_for_a_cache().as_deref(), Some("route:*=alt"));
        WorkKernel::only(Arc::new(Named("alt"))).run(|| assert_eq!(route_for_a_cache().as_deref(), Some("route:*=alt alone")));
        WorkKernel::solidcore().run(|| assert_eq!(route_for_a_cache(), None));
        install(vec![Arc::new(Named("alt"))], Route::parse("fillet=alt").0);
        assert_eq!(route_for_a_cache().as_deref(), Some("route:fillet=alt"));
        install(Vec::new(), Route::default());
    }

    /// Designs run on the program's kernels until one is named for them; a thread's own choice stands
    /// before it, and goes when its work ends.
    #[test]
    fn designs_have_a_kernel_of_their_own_once_one_is_named() {
        let _routing = routing();
        let name = || for_designs().map(|k| k.name());
        assert_eq!(name(), None);
        with_for_designs(Arc::new(Named("mine")), || assert_eq!(name(), Some("mine")));
        set_for_designs(Some(Arc::new(Named("alt"))));
        with_for_designs(Arc::new(Named("mine")), || assert_eq!(name(), Some("mine")));
        assert_eq!((name(), first()), (Some("alt"), None), "the program's route is as it was");
        set_for_designs(None);
        assert_eq!(name(), None);
    }

    /// Switching the program inside a piece of work switches the program, not the work, and the
    /// kernel to go back to is the program's.
    #[test]
    fn a_switch_inside_work_is_the_programs() {
        let _routing = routing();
        *START.write().unwrap() = None;
        offer(vec![Arc::new(Named("alt"))]);
        WorkKernel::only(Arc::new(Named("probe"))).run(|| {
            switch(Some("alt")).unwrap();
            assert_eq!(first().as_deref(), Some("probe"));
        });
        assert_eq!(first().as_deref(), Some("alt"));
        assert!(switch_to_start());
        assert_eq!(first(), None, "the program started on solidcore, not on the work's kernel");
        offer(Vec::new());
        *START.write().unwrap() = None;
    }

    /// What a caller set on the thread does not reach into work on one kernel: not another kernel
    /// ([`with`]), not solidcore answering in its place ([`with_fallback`]). Both are back after.
    /// Inside a kernel's own work ([`bypassed`]) no kernel is asked there either.
    #[test]
    fn work_on_one_kernel_leaves_out_what_its_caller_set() {
        let asked = || active_for("boolean").map(|k| k.backend().0);
        let probe = WorkKernel::only(Arc::new(Named("probe")));
        with(Arc::new(Named("alt")), || {
            with_fallback(Fallback::Solidcore, || {
                probe.run(|| assert_eq!((asked(), fallback()), (Some("probe"), Fallback::Refuse)));
                WorkKernel::solidcore().run(|| assert_eq!((asked(), fallback()), (None, Fallback::Refuse)));
                assert_eq!((asked(), fallback()), (Some("alt"), Fallback::Solidcore));
            });
        });
        bypassed(|| probe.run(|| assert_eq!(asked(), None)));
    }

    /// A kernel for work is found by name among those offered; solidcore always is.
    #[test]
    fn a_kernel_for_work_is_found_by_its_name() {
        let _routing = routing();
        offer(vec![Arc::new(Named("alt"))]);
        assert_eq!(WorkKernel::named(" alt ").unwrap().name(), "alt");
        assert_eq!(WorkKernel::named("solidcore").unwrap().name(), "solidcore");
        assert!(WorkKernel::named("missing").unwrap_err().contains("no kernel missing"));
        offer(Vec::new());
    }

    /// Everything a thread was told of kernels goes with work handed to another thread, which has
    /// its own back after.
    #[test]
    fn another_thread_takes_over_the_callers_kernels() {
        let handed = WorkKernel::only(Arc::new(Named("probe"))).run(|| {
            let all = thread_kernels();
            (all, bypassed(thread_kernels), with(Arc::new(Named("inner")), || with_fallback(Fallback::Solidcore, thread_kernels)))
        });
        let (work, own, scoped) = handed;
        let carried = WorkKernel::only(Arc::new(Named("carried"))).run(|| carrying(active_name));
        std::thread::spawn(move || {
            assert_eq!(carried(), Some("carried"));
            assert_eq!(work.within(|| (active_name(), fallback())), (Some("probe"), Fallback::Refuse));
            assert_eq!(own.within(active_name), None);
            assert_eq!(scoped.within(|| (active_name(), fallback())), (Some("inner"), Fallback::Solidcore));
            assert!(super::work().is_none() && SCOPED.with(|s| s.borrow().is_none()) && !BYPASSED.with(Cell::get));
        })
        .join()
        .unwrap();
    }

    /// A failure solidcore refuses too takes its fallback back and is counted as that.
    #[test]
    fn a_failure_refused_too_is_no_fallback() {
        let (op, what) = ("asked::tests refused", "asked::tests refused: probe failed");
        counted(op, "probe", Outcome::Failed);
        assert!(fell_back(what));
        refused_too(op, "probe", what);
        assert!(!fallbacks().iter().any(|(k, _)| k == what), "the fallback is taken back");
        let got = counts().into_iter().find(|((o, _), _)| o == op).map(|(_, c)| (c.failed, c.refused_too));
        assert_eq!(got, Some((1, 1)));
    }

    /// The first fallback of a kind says so (the caller logs it once); all are counted.
    #[test]
    fn fallbacks_count_every_one_and_flag_the_first() {
        let what = "asked::tests: an operation the probe does not take";
        assert!(fell_back(what));
        assert!(!fell_back(what));
        assert_eq!(fallbacks().into_iter().find(|(k, _)| k == what).map(|(_, n)| n), Some(2));
    }

    /// Each operation is asked of the registered kernel the route names for it, the rest of the
    /// one asked first; a kernel the route names that is not registered is never asked, and a
    /// scoped kernel wins over the route on its thread.
    #[test]
    fn each_operation_is_asked_of_the_kernel_its_route_names() {
        let _routing = routing();
        let (want, ignored) = Route::parse("fillet=probe,boolean=solidcore,extrude=missing,*=alt");
        assert!(ignored.is_empty());
        install(vec![Arc::new(Named("alt")), Arc::new(Named("probe"))], want.clone());
        let asked = |op: &str| active_for(op).map(|k| k.backend().0);
        assert_eq!(route(), want);
        assert_eq!(
            [asked("fillet"), asked("boolean"), asked("extrude"), asked("shell"), active_name()],
            [Some("probe"), None, None, Some("alt"), Some("alt")]
        );
        assert!(asks(BackendId("probe")) && asks(BackendId("alt")) && !asks(BackendId("missing")) && !asks(BackendId("inner")));
        with(Arc::new(Named("inner")), || assert!(asked("boolean") == Some("inner") && asks(BackendId("inner")) && !asks(BackendId("alt"))));
        bypassed(|| assert_eq!(asked("fillet"), None));
        register(Arc::new(Named("probe")));
        assert_eq!([asked("fillet"), asked("boolean")], [Some("probe"), Some("probe")], "registering one kernel asks it first for all");
        install(Vec::new(), Route::default());
        assert_eq!(asked("fillet"), None);
    }

    /// Each ask is counted by operation and kernel with its outcome.
    #[test]
    fn each_ask_is_counted_by_operation_and_kernel() {
        let op = "asked::tests::op";
        counted(op, "probe", Outcome::Made);
        counted(op, "probe", Outcome::Made);
        counted(op, "probe", Outcome::Declined);
        counted(op, "alt", Outcome::Failed);
        counted(op, "alt", Outcome::NotHeld);
        counted(op, "alt", Outcome::Imported);
        import_took(op, "alt", std::time::Duration::from_micros(3));
        import_took(op, "alt", std::time::Duration::from_micros(4));
        let got: Vec<_> = counts().into_iter().filter(|((o, _), _)| o == op).collect();
        assert_eq!(
            got,
            [
                (
                    (op.to_owned(), "alt".to_owned()),
                    Counts { made: 0, declined: 0, failed: 1, refused_too: 0, not_held: 1, imported: 1, import_nanos: 7000 }
                ),
                (
                    (op.to_owned(), "probe".to_owned()),
                    Counts { made: 2, declined: 1, failed: 0, refused_too: 0, not_held: 0, imported: 0, import_nanos: 0 }
                )
            ]
        );
    }

    /// Solidcore answers what the routed kernel does not make unless the program refuses it.
    #[test]
    fn the_fallback_is_solidcore_unless_set_to_refuse() {
        let _routing = routing();
        assert_eq!(fallback(), Fallback::Solidcore);
        set_fallback(Fallback::Refuse);
        assert_eq!(fallback(), Fallback::Refuse);
        with_fallback(Fallback::Solidcore, || assert_eq!(fallback(), Fallback::Solidcore));
        set_fallback(Fallback::Solidcore);
        assert_eq!(fallback(), Fallback::Solidcore);
        with_fallback(Fallback::Refuse, || assert_eq!(fallback(), Fallback::Refuse));
        assert_eq!(fallback(), Fallback::Solidcore, "the thread's policy comes back");
    }

    /// Once an op sink is set, each counted operation reaches it with the feature whose scope
    /// is open on its thread (none outside one, the earlier one back when a scope ends) and the
    /// router's reason when it gives one; a second sink is refused.
    #[test]
    fn an_op_sink_hears_each_operation_with_its_feature() {
        type Heard = (Option<String>, Outcome, Option<String>);
        let heard: Arc<Mutex<Vec<Heard>>> = Arc::default();
        let into = heard.clone();
        let sink: OpSink = Box::new(move |e: &OpEvent<'_>| {
            if e.op.starts_with("asked::tests sink") {
                into.lock().unwrap().push((e.feature.map(str::to_owned), e.outcome, e.reason.map(str::to_owned)));
            }
        });
        // Another test may have set it in this process: then this one's checks still hold.
        if set_op_sink(sink).is_err() {
            return;
        }
        assert!(set_op_sink(Box::new(|_: &OpEvent<'_>| {})).is_err(), "one sink per program");
        counted("asked::tests sink a", "probe", Outcome::Made);
        {
            let _outer = feature_scope("Fillet1");
            counted("asked::tests sink b", "probe", Outcome::Declined);
            {
                let _inner = feature_scope("Shell2");
                counted("asked::tests sink c", "probe", Outcome::NotHeld);
            }
            counted_with("asked::tests sink d", "probe", Outcome::Failed, Some("failed (no)"));
        }
        counted("asked::tests sink e", "probe", Outcome::Made);
        let some = |f: &str| Some(f.to_owned());
        let got = heard.lock().unwrap().clone();
        assert_eq!(
            got,
            [
                (None, Outcome::Made, None),
                (some("Fillet1"), Outcome::Declined, None),
                (some("Shell2"), Outcome::NotHeld, None),
                (some("Fillet1"), Outcome::Failed, some("failed (no)")),
                (None, Outcome::Made, None)
            ]
        );
    }

    #[test]
    fn concurrent_route_and_registered_do_not_deadlock() {
        use std::time::{Duration, Instant};

        const CHILD_ENV: &str = "SOLIDCRAFT_ASKED_LOCK_STRESS_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let exe = std::env::current_exe().expect("current test binary path");
            let mut child = std::process::Command::new(exe)
                .args(["--exact", "asked::tests::concurrent_route_and_registered_do_not_deadlock"])
                .env(CHILD_ENV, "1")
                .spawn()
                .expect("spawn deadlock stress child");
            let deadline = Instant::now() + Duration::from_secs(10);
            let status = loop {
                if let Some(status) = child.try_wait().expect("poll deadlock stress child") {
                    break status;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("deadlocked/timed out waiting for stress child process");
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            assert!(status.success(), "stress child failed with status {status}");
            return;
        }

        let _routing = routing();
        let readers_per_side = 4usize;
        let writers = 2usize;
        let iters = 20_000usize;
        let mut handles = Vec::with_capacity(readers_per_side * 2 + writers);
        for _ in 0..readers_per_side {
            handles.push(std::thread::spawn(move || {
                for _ in 0..iters {
                    let _ = active_for("");
                }
            }));
        }
        for _ in 0..readers_per_side {
            handles.push(std::thread::spawn(move || {
                for _ in 0..iters {
                    let _ = registered();
                    let _ = asks(BackendId("probe"));
                }
            }));
        }
        for _ in 0..writers {
            handles.push(std::thread::spawn(move || {
                for _ in 0..iters {
                    install(Vec::new(), Route::first(Some("probe")));
                }
            }));
        }
        for h in handles {
            h.join().expect("stress worker panicked");
        }
        install(Vec::new(), Route::default());
    }
}
