//! Progress and cooperative cancellation for a long evaluation (opening a large design) run
//! off the window thread. The caller wraps the work in [`watch`]; the timeline's evaluation
//! loop reports each feature it reaches and, once [`Progress::cancel`] is called, skips the
//! rest. The kernel work of the feature it is on stops too, at the kernel's next check (#10577):
//! a long boolean no longer runs to its end after Cancel. Nothing changes for evaluations that
//! are not watched.

use std::cell::RefCell;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
};

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;

/// Shared between the worker evaluating a design and the window showing its progress.
#[derive(Debug)]
pub struct Progress {
    state: AtomicU8,
    done: AtomicUsize,
    total: AtomicUsize,
    /// The feature the evaluation waits at until cancelled ([`Progress::hold_at`]).
    hold: AtomicUsize,
    /// Long work inside one feature (reading a large STEP file): its step and how far it is.
    work_stage: std::sync::Mutex<&'static str>,
    work_done: AtomicUsize,
    work_total: AtomicUsize,
    /// The item a command works through one at a time (the linked design Update Links reads
    /// again): its name, its place and how many there are ([`item`]).
    item: std::sync::Mutex<Option<(String, usize, usize)>>,
    /// Importer name and whether it is preparing its component rather than converting.
    importer: std::sync::Mutex<Option<(String, bool)>>,
    /// When the importer began, preparing included: how long a plugin import has run.
    importer_since: std::sync::Mutex<Option<web_time::Instant>>,
    /// A window wants the model as far as it is built, to show while the rest is ([`Progress::want_partial`]).
    partial_wanted: AtomicBool,
    /// The latest such model and when it was offered.
    partial: std::sync::Mutex<(Option<Partial>, Option<web_time::Instant>)>,
    /// Over the kernel work of the watched evaluation ([`watch`]): stopped on Cancel.
    stop: solidcraft_kernel::Stop,
    /// What the kernels at work asked to be told of a Cancel by (`Watch::on_cancel`).
    on_cancel: std::sync::Mutex<Vec<std::sync::Weak<CancelHook>>>,
}

/// What a kernel runs when the work is cancelled.
type CancelHook = dyn Fn() + Send + Sync;

/// The model as far as an evaluation has built it, placed in the world as the design places it.
#[derive(Clone, Debug)]
pub struct Partial {
    /// Features evaluated.
    pub features: usize,
    pub world: Arc<crate::ModelState>,
}

/// How often an evaluation offers the model built so far.
const PARTIAL_EVERY: std::time::Duration = std::time::Duration::from_millis(1500);

impl Default for Progress {
    fn default() -> Self {
        Progress {
            state: AtomicU8::new(RUNNING),
            done: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            hold: AtomicUsize::new(usize::MAX),
            work_stage: std::sync::Mutex::new(""),
            work_done: AtomicUsize::new(0),
            work_total: AtomicUsize::new(0),
            item: std::sync::Mutex::new(None),
            importer: std::sync::Mutex::new(None),
            importer_since: std::sync::Mutex::new(None),
            partial_wanted: AtomicBool::new(false),
            partial: std::sync::Mutex::new((None, None)),
            stop: solidcraft_kernel::Stop::new(),
            on_cancel: std::sync::Mutex::new(Vec::new()),
        }
    }
}

impl Progress {
    /// Ask the watched evaluation to stop at its next feature, and its kernel work at the
    /// kernel's next check. Marked cancelled first: a feature its stopped kernel call fails is
    /// then never kept in the evaluation cache ([`Evaluation::cancelled`]).
    pub fn cancel(&self) {
        if self.state.compare_exchange(RUNNING, CANCELLED, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            self.stop.stop();
            // Run outside the lock: a hook may end work that sets another.
            let hooks = self.on_cancel.lock().map(|mut hooks| std::mem::take(&mut *hooks)).unwrap_or_default();
            for hook in hooks.iter().filter_map(std::sync::Weak::upgrade) {
                hook();
            }
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Relaxed) == CANCELLED
    }
    /// Whether an irreversible write has accepted the commit and must finish.
    pub fn is_committing(&self) -> bool {
        self.state.load(Ordering::Relaxed) == COMMITTING
    }
    /// Save All and linked drawings share one progress handle across files. The next file
    /// can be cancelled once the previous one is complete. Never clear an accepted cancel.
    pub fn next_save(&self) {
        let _ = self.state.compare_exchange(COMMITTING, RUNNING, Ordering::Relaxed, Ordering::Relaxed);
    }
    /// Make the watched evaluation wait before feature `index` until it is cancelled: tests
    /// use it to act while a load is certainly still running, whatever the machine's speed.
    pub fn hold_at(&self, index: usize) {
        self.hold.store(index, Ordering::Relaxed);
    }
    /// Features evaluated so far and the timeline's length (0 before evaluation starts).
    pub fn features(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }
    /// Ask the watched evaluation to offer the model as far as it is built, now and then.
    pub fn want_partial(&self) {
        self.partial_wanted.store(true, Ordering::Relaxed);
    }
    /// The model as far as it was built when last offered, once (`None` until there is a newer one).
    pub fn take_partial(&self) -> Option<Partial> {
        self.partial.lock().ok().and_then(|mut p| p.0.take())
    }
    /// Long work inside a feature, such as reading a large STEP file: (step, done, total);
    /// `None` while there is none to show.
    pub fn work(&self) -> Option<(&'static str, usize, usize)> {
        let total = self.work_total.load(Ordering::Relaxed);
        let stage = self.work_stage.lock().map(|s| *s).unwrap_or("");
        (total > 0 && !stage.is_empty()).then(|| (stage, self.work_done.load(Ordering::Relaxed).min(total), total))
    }
    /// A running importer's name and preparation flag, if it is in the importer worker.
    pub fn importer(&self) -> Option<(String, bool)> {
        self.importer.lock().ok().and_then(|stage| stage.clone())
    }

    /// How long the running importer has run, preparing its component included; `None` when no
    /// importer runs.
    pub fn importer_elapsed(&self) -> Option<std::time::Duration> {
        self.importer().and(self.importer_since.lock().ok().and_then(|since| *since)).map(|since| since.elapsed())
    }

    /// The item being worked on, as [`item`] reported it: (name, index from 0, count).
    pub fn item(&self) -> Option<(String, usize, usize)> {
        self.item.lock().ok().and_then(|i| i.clone())
    }
}

/// Tell a watcher which item a command is on (`name`, `index` from 0 of `count`), such as the
/// linked design Update Links reads again; `None` once it is past them. Nothing happens unless
/// the work is watched ([`watch`]).
pub fn item(current: Option<(&str, usize, usize)>) {
    CURRENT.with(|c| {
        if let Some(cur) = c.borrow().as_ref()
            && let Ok(mut i) = cur.progress.item.lock()
        {
            *i = current.map(|(name, index, count)| (name.to_string(), index.min(count), count));
        }
    });
}

/// Report the importer worker's stage without disturbing linked-design or kernel progress.
pub fn importer_stage(stage: Option<(&str, bool)>) {
    if let Some(progress) = current()
        && let Ok(mut slot) = progress.importer.lock()
    {
        if let Ok(mut since) = progress.importer_since.lock() {
            // From the first stage on: preparing the component, then converting, is one import.
            *since = if stage.is_none() { None } else { since.or_else(|| Some(web_time::Instant::now())) };
        }
        *slot = stage.map(|(name, preparing)| (name.to_owned(), preparing));
    }
}

/// The kernel's long work (STEP import) reports to the same progress and stops on Cancel.
struct KernelWatch(Arc<Progress>);

impl solidcraft_kernel::watch::Watch for KernelWatch {
    fn cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
    fn on_cancel(&self, hook: &Arc<CancelHook>) {
        // Asked under the lock `cancel` takes the hooks under, after it marked the work cancelled:
        // the hook is either taken there or run here, never both and never neither.
        let cancelled = self.0.on_cancel.lock().map_or(true, |mut hooks| {
            let cancelled = self.0.is_cancelled();
            if !cancelled {
                hooks.retain(|hook| hook.strong_count() > 0);
                hooks.push(Arc::downgrade(hook));
            }
            cancelled
        });
        if cancelled && self.0.is_cancelled() {
            hook();
        }
    }
    fn begin_commit(&self) -> bool {
        matches!(self.0.state.compare_exchange(RUNNING, COMMITTING, Ordering::Relaxed, Ordering::Relaxed), Ok(_) | Err(COMMITTING))
    }
    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        if let Ok(mut s) = self.0.work_stage.lock() {
            *s = stage;
        }
        self.0.work_total.store(total, Ordering::Relaxed);
        self.0.work_done.store(done, Ordering::Relaxed);
    }
}

struct Current {
    progress: Arc<Progress>,
    /// Nested evaluations (derived designs) don't overwrite the outer timeline's count.
    depth: usize,
}

thread_local! {
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

/// Run `f` with `progress` watching every evaluation it makes on this thread.
pub fn watch<R>(progress: Arc<Progress>, f: impl FnOnce() -> R) -> R {
    watch_at(progress, 0, f)
}

/// Run `f` on a worker thread under the caller's `progress` as a nested evaluation (`depth >= 1`),
/// so cooperative cancellation (`Progress::cancel`, kernel `Stop`/`Watch`, sketch `cancel`) reaches
/// the worker without overwriting the outer timeline's feature progress or triggering `hold_at`.
pub fn watch_nested<R>(progress: Option<Arc<Progress>>, f: impl FnOnce() -> R) -> R {
    match progress {
        Some(progress) => watch_at(progress, 1, f),
        None => f(),
    }
}

fn watch_at<R>(progress: Arc<Progress>, depth: usize, f: impl FnOnce() -> R) -> R {
    let kernel = Arc::new(KernelWatch(progress.clone()));
    let stop = progress.stop.clone();
    let previous = CURRENT.with(|c| c.replace(Some(Current { progress, depth })));
    struct Restore(Option<Option<Current>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                CURRENT.with(|c| *c.borrow_mut() = previous);
            }
        }
    }
    let _restore = Restore(Some(previous));
    // The sketch solves of the watched work stop on Cancel too, those a command runs itself as
    // well as an evaluation's.
    stop.within(|| match solidcraft_kernel::stop_token() {
        Some(token) => solidcraft_sketch::cancel::within(&token, || solidcraft_kernel::watch::watching(kernel, f)),
        None => solidcraft_kernel::watch::watching(kernel, f),
    })
}

/// The progress watching this thread, to watch work this thread hands to another one.
pub fn current() -> Option<Arc<Progress>> {
    CURRENT.with(|c| c.borrow().as_ref().map(|cur| cur.progress.clone()))
}

/// Whether the watch over this thread's evaluations asked them to stop. Work done after that may
/// have been cut short: it is not kept.
pub fn cancelled() -> bool {
    CURRENT.with(|c| c.borrow().as_ref().is_some_and(|cur| cur.progress.is_cancelled()))
}

/// Whether the work on this thread was asked to stop: by the watch over its evaluation, by the
/// kernel's own watch, or by its stop token.
pub(crate) fn stopped() -> bool {
    cancelled() || solidcraft_kernel::watch::cancelled() || solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled())
}

/// An error once the work on this thread was asked to stop, for the long loops of `what` that no
/// kernel call would stop.
pub(crate) fn not_stopped(what: &str) -> crate::Result<()> {
    if stopped() { Err(solidcraft_kernel::KernelError::Stopped(format!("{what}: cancelled")).into()) } else { Ok(()) }
}

/// Entered at the start of an evaluation; the guard leaves it.
pub(crate) struct Evaluation {
    outer: bool,
}

pub(crate) fn begin(total: usize) -> Evaluation {
    let outer = CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        let Some(cur) = c.as_mut() else { return false };
        cur.depth += 1;
        if cur.depth == 1 {
            cur.progress.total.store(total, Ordering::Relaxed);
            cur.progress.done.store(0, Ordering::Relaxed);
            true
        } else {
            false
        }
    });
    Evaluation { outer }
}

impl Evaluation {
    /// Whether the watcher asked to stop. A feature cut short then (a STEP import that stopped
    /// part way) failed only because of it: its result must not be kept for the same inputs, as
    /// the evaluation cache is shared with the model a preview was copied from (#7167).
    pub(crate) fn cancelled(&self) -> bool {
        CURRENT.with(|c| c.borrow().as_ref().is_some_and(|cur| cur.progress.is_cancelled()))
    }

    /// Feature index at which the outer evaluation is configured to pause (`usize::MAX` when none
    /// or for nested evaluations). Parallel prefetch waves never decode features at or past this
    /// index so `Progress::hold_at` pauses before they run.
    pub(crate) fn hold_limit(&self) -> usize {
        if !self.outer {
            return usize::MAX;
        }
        CURRENT.with(|c| c.borrow().as_ref().map_or(usize::MAX, |cur| cur.progress.hold.load(Ordering::Relaxed)))
    }

    /// Feature `index` is next. True when the watcher asked to stop: skip it.
    pub(crate) fn step(&self, index: usize) -> bool {
        CURRENT.with(|c| {
            let c = c.borrow();
            let Some(cur) = c.as_ref() else { return false };
            if self.outer {
                cur.progress.done.store(index, Ordering::Relaxed);
                // Long work is inside one feature: the last one's count (a STEP conversion's
                // "1 of 1") is over once the next begins, and would hide "Rebuilding feature N of M".
                // A cancelled evaluation begins no other feature: where the last one stopped stays.
                if !cur.progress.is_cancelled() {
                    cur.progress.work_total.store(0, Ordering::Relaxed);
                }
                while index == cur.progress.hold.load(Ordering::Relaxed) && !cur.progress.is_cancelled() {
                    #[cfg(not(target_arch = "wasm32"))]
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    #[cfg(target_arch = "wasm32")]
                    std::hint::spin_loop();
                }
            }
            cur.progress.is_cancelled()
        })
    }
}

impl Evaluation {
    /// The outer evaluation has built the model up to feature `features`: a watcher that wants
    /// partial models gets it, placed by `doc`, at most every [`PARTIAL_EVERY`] (the first one
    /// after one interval, so a design that opens quickly offers none).
    #[cfg(test)]
    pub(crate) fn offer(&self, features: usize, doc: &crate::Document, state: &Arc<crate::ModelState>) {
        self.offer_with(features, || crate::world_state(doc, state).ok().map(Arc::new));
    }

    /// Like [`Self::offer`], building the preview world lazily only when a partial update is due.
    pub(crate) fn offer_with(&self, features: usize, world: impl FnOnce() -> Option<Arc<crate::ModelState>>) {
        if !self.outer {
            return;
        }
        let progress = CURRENT.with(|c| c.borrow().as_ref().map(|cur| cur.progress.clone()));
        let Some(progress) = progress.filter(|p| p.partial_wanted.load(Ordering::Relaxed) && !p.is_cancelled()) else { return };
        let now = web_time::Instant::now();
        let due = match progress.partial.lock() {
            Ok(mut p) => match p.1 {
                None => {
                    p.1 = Some(now);
                    false
                }
                Some(last) => now.duration_since(last) >= PARTIAL_EVERY,
            },
            Err(_) => false,
        };
        if !due {
            return;
        }
        // A world that cannot be placed is shown with the evaluation's own error, at its end.
        let Some(world) = world() else { return };
        if let Ok(mut p) = progress.partial.lock() {
            *p = (Some(Partial { features, world }), Some(web_time::Instant::now()));
        }
    }
}

impl Drop for Evaluation {
    fn drop(&mut self) {
        CURRENT.with(|c| {
            if let Some(cur) = c.borrow_mut().as_mut() {
                cur.depth = cur.depth.saturating_sub(1);
                if self.outer {
                    let total = cur.progress.total.load(Ordering::Relaxed);
                    cur.progress.done.store(total, Ordering::Relaxed);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::watch::Watch;

    #[test]
    fn cancellation_and_commit_are_mutually_exclusive() {
        let progress = Arc::new(Progress::default());
        let watcher = KernelWatch(progress.clone());
        progress.cancel();
        assert!(!watcher.begin_commit());
        assert!(progress.is_cancelled());
        assert!(!progress.is_committing());

        let progress = Arc::new(Progress::default());
        let watcher = KernelWatch(progress.clone());
        assert!(watcher.begin_commit());
        progress.cancel();
        assert!(progress.is_committing());
        assert!(!progress.is_cancelled());
        progress.next_save();
        assert!(!progress.is_committing());
        progress.cancel();
        progress.next_save();
        assert!(progress.is_cancelled());
        assert!(!watcher.begin_commit());
    }

    /// A kernel that asked to be told of a Cancel is told once, also when it asks after it. One
    /// whose call has ended is not.
    #[test]
    fn a_cancel_runs_each_kernels_hook_once() {
        let progress = Arc::new(Progress::default());
        let hook = |told: &Arc<AtomicUsize>| -> Arc<CancelHook> {
            let told = told.clone();
            Arc::new(move || _ = told.fetch_add(1, Ordering::Relaxed))
        };
        let told: [Arc<AtomicUsize>; 3] = Default::default();
        let [during, ended, after] = [&told[0], &told[1], &told[2]].map(hook);
        let watcher = KernelWatch(progress.clone());
        watcher.on_cancel(&during);
        watcher.on_cancel(&ended);
        drop(ended);
        let counts = || told.each_ref().map(|t| t.load(Ordering::Relaxed));
        assert_eq!(counts(), [0, 0, 0]);
        progress.cancel();
        assert_eq!(counts(), [1, 0, 0]);
        watcher.on_cancel(&after);
        progress.cancel();
        assert_eq!(counts(), [1, 0, 1]);
    }

    #[test]
    fn unwatched_evaluations_never_stop_and_watched_ones_report_and_stop() {
        let e = begin(3);
        assert!(!e.step(0));
        drop(e);
        let p = Arc::new(Progress::default());
        watch(p.clone(), || {
            let e = begin(5);
            assert!(!e.step(2));
            assert_eq!(p.features(), (2, 5));
            {
                let inner = begin(100);
                assert!(!inner.step(50));
            }
            assert_eq!(p.features(), (2, 5), "a nested evaluation keeps the outer count");
            p.cancel();
            assert!(e.step(3));
        });
        assert_eq!(p.features(), (5, 5));
        assert!(!begin(1).step(0), "the watch ends with its scope");
    }

    /// A cancelled evaluation begins no feature after the one stopped: its work, how far it got,
    /// stays to be read (a cancelled import's read, part way through the file).
    #[test]
    fn a_cancelled_evaluation_keeps_where_its_last_feature_stopped() {
        let p = Arc::new(Progress::default());
        watch(p.clone(), || {
            let e = begin(3);
            let _ = e.step(0);
            solidcraft_kernel::watch::Watch::progress(&KernelWatch(p.clone()), "reading", 40, 300);
            p.cancel();
            assert!(e.step(1), "cancelled: skip it");
            assert_eq!(p.work(), Some(("reading", 40, 300)));
        });
    }

    /// A feature's long work is its own: the next feature begun, its count is gone and the
    /// timeline's shows (Update Links' card read "Converting solid 1 of 1" over a part's rebuild).
    #[test]
    fn the_next_feature_clears_the_last_ones_long_work() {
        let p = Arc::new(Progress::default());
        watch(p.clone(), || {
            let e = begin(3);
            let _ = e.step(0);
            solidcraft_kernel::watch::Watch::progress(&KernelWatch(p.clone()), "converting", 0, 1);
            assert_eq!(p.work(), Some(("converting", 0, 1)));
            let _ = e.step(1);
            assert_eq!(p.work(), None, "the conversion was the last feature's");
            assert_eq!(p.features(), (1, 3));
        });
    }

    /// Cancel reaches the kernel work of a watched evaluation, even under the token of the
    /// design whose job it is (#10577): a boolean asked for after it is refused, rather than
    /// running to its end.
    #[test]
    fn cancel_stops_the_kernel_work_under_the_watch() {
        use cad_values::Vec3;
        // Two cylinders crossing at right angles: a boolean only the kernel answers.
        let a = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, -10.0), Vec3::Z, 3.0, 20.0).unwrap();
        let b = solidcraft_kernel::cylinder(Vec3::new(-10.0, 0.0, 0.0), Vec3::X, 2.0, 20.0).unwrap();
        let design = solidcraft_kernel::Stop::new();
        let union = || design.within(|| solidcraft_kernel::boolean(&a, &b, solidcraft_kernel::BoolOp::Union));
        let p = Arc::new(Progress::default());
        assert!(watch(p.clone(), union).is_ok_and(|u| u.is_some()), "a watch alone stops nothing");
        p.cancel();
        let stopped = watch(p.clone(), union);
        assert!(stopped.as_ref().is_err_and(|e| e.to_string().contains("cancel")), "{stopped:?}");
        assert!(!design.is_stopped(), "the design's own token goes on");
        assert!(union().is_ok_and(|u| u.is_some()), "and so does its work outside the watch");
    }

    /// Cancel reaches the sketch solves of the watched work too: a solve asked for after it does
    /// no iteration and fails, the sketch as it was; outside the watch it iterates.
    #[test]
    fn cancel_stops_a_sketch_solve_under_the_watch() {
        use solidcraft_sketch::{ConstraintKind, Sketch, SolveStatus};
        let mut sk = Sketch::new();
        let l = sk.add_line(cad_values::Vec2::new(0.0, 0.0), cad_values::Vec2::new(10.0, 1.0), None, None, None).unwrap();
        sk.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
        sk.add_constraint(ConstraintKind::Vertical { l }, None).unwrap();
        sk.add_constraint(ConstraintKind::Length { l, value: 10.0 }, None).unwrap();
        let doc = crate::Document::new("cancel");
        let stored = sk.driving_values();
        let solve = || {
            let mut s = sk.clone();
            let report = doc.solve_sketch(&Default::default(), &mut s, &stored, None).unwrap();
            (report, s)
        };
        let p = Arc::new(Progress::default());
        p.cancel();
        let (stopped, after) = watch(p, solve);
        assert_eq!(stopped.status, SolveStatus::Failed, "{stopped:?}");
        assert_eq!(stopped.iterations, 0, "{stopped:?}");
        assert_eq!(after.points, sk.points);
        let (free, _) = solve();
        assert!(free.iterations > 0, "{free:?}");
        // A solve a command runs itself, outside an evaluation, stops too.
        let p = Arc::new(Progress::default());
        p.cancel();
        let mut direct = sk.clone();
        let report = watch(p, || solidcraft_sketch::solve(&mut direct));
        assert_eq!((report.status, report.iterations), (SolveStatus::Failed, 0), "{report:?}");
        assert_eq!(direct.points, sk.points);
    }

    /// The item a command is on reaches its watcher, and only a watcher.
    #[test]
    fn items_go_to_the_watcher() {
        item(Some(("unwatched", 0, 1)));
        let p = Arc::new(Progress::default());
        assert_eq!(p.item(), None);
        watch(p.clone(), || {
            item(Some(("plate", 1, 3)));
            assert_eq!(p.item(), Some(("plate".to_string(), 1, 3)));
            item(None);
        });
        assert_eq!(p.item(), None, "cleared once past the items");
        item(Some(("after", 0, 1)));
        assert_eq!(p.item(), None, "the watch ends with its scope");
    }

    /// A watcher that asks for partial models gets the model built so far, placed, now and then;
    /// one that doesn't ask, or an unwatched evaluation, never pays for it.
    #[test]
    fn partial_models_go_only_to_a_watcher_that_wants_them() {
        let mut doc = crate::Document::new("partial");
        let block = crate::FeatureKind::Box {
            corner: crate::point_expr(cad_values::Vec3::ZERO),
            length: "2 mm".into(),
            width: "3 mm".into(),
            height: "4 mm".into(),
            operation: crate::Operation::NewBody,
            centred: false,
            turn: None,
        };
        doc.add_feature(block, Some("Block")).unwrap();
        let mut model = crate::Model::default();
        model.evaluate(&doc);
        let state = model.state();
        let offer = |p: &Arc<Progress>| {
            watch(p.clone(), || {
                let e = begin(1);
                e.offer(1, &doc, &state);
            })
        };
        let p = Arc::new(Progress::default());
        offer(&p);
        assert!(p.take_partial().is_none(), "not asked for");
        p.want_partial();
        offer(&p);
        assert!(p.take_partial().is_none(), "nothing in the first interval: a quick open offers none");
        if let Ok(mut g) = p.partial.lock() {
            g.1 = web_time::Instant::now().checked_sub(PARTIAL_EVERY * 2);
        }
        offer(&p);
        let partial = p.take_partial().unwrap();
        assert_eq!(partial.features, 1);
        assert_eq!(partial.world.bodies.len(), 1);
        assert!(p.take_partial().is_none(), "taken once");
        offer(&p);
        assert!(p.take_partial().is_none(), "not again within the interval");
    }
}

#[test]
fn importer_stages_belong_to_the_watched_operation() {
    let progress = Arc::new(Progress::default());
    let unrelated = Progress::default();
    watch(progress.clone(), || {
        item(Some(("linked design", 0, 2)));
        std::thread::scope(|scope| {
            let p = progress.clone();
            scope.spawn(move || watch(p, || importer_stage(Some(("Converter", true))))).join().unwrap();
        });
        assert_eq!(progress.importer(), Some(("Converter".into(), true)));
        importer_stage(Some(("Converter", false)));
        assert_eq!(progress.importer(), Some(("Converter".into(), false)));
        assert_eq!(progress.item(), Some(("linked design".into(), 0, 2)));
        assert_eq!(unrelated.importer(), None);
        importer_stage(None);
        assert_eq!(progress.importer(), None);
    });
}
