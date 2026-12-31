//! The second build of a design a window opens, where a build names a kernel for designs: the window
//! shows the design at once on solidcore, as it was saved. Once a change of the person's alters its
//! shape, the designs' kernel builds it as it is then, beside the window: a design somebody only looks
//! at costs nothing. Comes it out there as it is, the design moves to that kernel; else it stays on solidcore and
//! says why ([`solidcraft_doc::kernel_stamp::RunsOn::instead_of`]). Nothing waits for it: not the window,
//! not an edit, and not a save, which saves the design as it runs then. The build has a process of its own
//! ([`super::kernel_trial_apart`]), keeps to one thread
//! ([`solidcraft_kernel::alone`]) and gives way to what the person has built ([`Session::rest_kernel_trial`]).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use solidcraft_doc::display_quality::DisplayQuality;
use solidcraft_doc::kernel_stamp::{InsteadOf, RunsOn, leaves_steps_out};
use solidcraft_doc::progress::{Progress, watch};
use solidcraft_doc::{Document, Model, ModelState};
use solidcraft_kernel::held_kernel::WorkKernel;

use super::kernel_answers::{Asked, Built};
use super::kernel_trial_apart::{self as apart, Answer, StartApart};
use super::open_on_kernel::instead_of_moving;
use super::open_saved_model::{edited, taken_ahead};
use crate::Session;

/// Asks the window for a frame.
type Wake = Arc<dyn Fn() + Send + Sync>;

/// A design on solidcore that is still to be built on `kernel`, the designs' own.
pub(crate) struct KernelTrial {
    kernel: WorkKernel,
    opened: Arc<Document>,
    /// What solidcore builds of it.
    shapes: Arc<ModelState>,
    /// A change altered a shape since.
    altered: bool,
    /// The design as last looked at, and since when it is as it is.
    seen: Arc<Document>,
    since: web_time::Instant,
    /// The build under way; `None` until the window is idle.
    build: Option<Build>,
    /// The design there was not enough free memory to build: tried again once it is changed.
    too_large: Option<Arc<Document>>,
}

struct Build {
    /// The design being built, as the window showed it.
    of: Arc<Document>,
    /// The design as last found to be what `of` builds.
    seen: Arc<Document>,
    progress: Arc<Progress>,
    /// It has ended, and waits to be taken up.
    over: Arc<AtomicBool>,
    /// Closed without an outcome where the build was stopped or fell over.
    outcome: Mutex<Receiver<Outcome>>,
}

enum Outcome {
    /// The kernel can't build the design as it is.
    Stays(RunsOn),
    Moves(Box<Moved>),
    /// Too little memory is free to build it ([`room_for`]).
    NoRoom,
}

/// The design on its kernel.
struct Moved {
    /// The design, where building it there changed what it stores (the names of an import's bodies).
    doc: Option<Document>,
    model: Model,
    /// What the refresh that takes it evaluates again ([`taken_ahead`]).
    ahead: Option<Model>,
}

/// Stops `build` at once. What it built and nobody took up is freed beside the window.
fn end_build(build: Option<Build>) {
    if let Some(build) = build {
        build.progress.cancel();
        free_beside(build);
    }
}

/// Drops `what`, which may hold a whole design's bodies, off the window's thread: freeing them there
/// held it for up to 0.1 s. Where no thread starts, the closure is dropped, and `what` with it.
pub(super) fn free_beside(what: impl Send + 'static) {
    let _ = std::thread::Builder::new().name("old bodies".into()).spawn(move || drop(what));
}

impl Drop for Build {
    /// A build nobody takes any more stops at its next feature.
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl KernelTrial {
    pub(super) fn on(kernel: WorkKernel, s: &Session) -> KernelTrial {
        let (opened, shapes) = (s.doc.clone(), s.model.state());
        KernelTrial { kernel, seen: opened.clone(), opened, shapes, altered: false, since: web_time::Instant::now(), build: None, too_large: None }
    }

    /// Whether the person altered a shape since the design was opened: a body more or less, or another
    /// one in its place. A name, a colour, what is shown and where a part is placed alter none. `doc` is
    /// the design now, with the bodies of `now`.
    fn altered(&mut self, doc: &Arc<Document>, now: &Arc<ModelState>) -> bool {
        if !Arc::ptr_eq(&self.seen, doc) {
            if edited(&self.seen, doc) {
                self.since = web_time::Instant::now();
            }
            self.seen = doc.clone();
        }
        let before = &self.shapes;
        if self.altered || Arc::ptr_eq(before, now) {
            return self.altered;
        }
        if !edited(&self.opened, doc) {
            // Rebuilt by this version of the program, not changed.
            self.shapes = now.clone();
            return false;
        }
        let same = before.bodies.len() == now.bodies.len() && before.bodies.iter().zip(&now.bodies).all(|(a, b)| a.body.same_shape(&b.body));
        self.altered = !same;
        self.altered
    }
}

impl Build {
    fn start(trial: &KernelTrial, s: &Session, quality: DisplayQuality, wake: Wake) -> Option<Build> {
        /// Wakes the window once the outcome is there, or the build fell over.
        struct AtEnd(Arc<AtomicBool>, Wake);
        impl Drop for AtEnd {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
                (self.1)();
            }
        }
        let start = apart::starter()?;
        let (progress, over) = (Arc::new(Progress::default()), Arc::new(AtomicBool::new(false)));
        let (send, outcome) = std::sync::mpsc::channel();
        let (watched, kernel, of, here, validation) = (progress.clone(), trial.kernel.clone(), s.doc.clone(), s.model.clone(), s.validation());
        let (opened, shapes) = (trial.opened.clone(), trial.shapes.clone());
        let free = solidcraft_kernel::available_memory_bytes();
        let at_end = AtEnd(over.clone(), wake);
        let build = move || {
            // Dropped last: what the window finds then is final.
            let _at_end = at_end;
            let send = send;
            if watched.is_cancelled() {
                return;
            }
            let running = watched.clone();
            let end = watch(running, || outcome_of(&*start, &kernel, Built(&opened, &shapes), &of, &here, free, validation, quality, &watched));
            if let Some(end) = end.filter(|_| !watched.is_cancelled()) {
                // The window let the build go: nobody asks.
                let _ = send.send(end);
            }
        };
        if let Err(why) = beside(Box::new(build)) {
            log::info!("the design is not built on its kernel beside the window: {why}");
            return None;
        }
        Some(Build { of: s.doc.clone(), seen: s.doc.clone(), progress, over, outcome: Mutex::new(outcome) })
    }

    fn runs(&self) -> bool {
        !self.over.load(Ordering::Acquire)
    }

    /// Whether `doc` builds as the design being built does.
    fn is_of(&mut self, doc: &Arc<Document>) -> bool {
        let same = Arc::ptr_eq(&self.seen, doc) || !edited(&self.of, doc);
        if same {
            self.seen = doc.clone();
        }
        same
    }

    /// `Err` while it runs; `Ok(None)` where it ended without an outcome.
    fn ended(&self, wait: bool) -> Result<Option<Outcome>, ()> {
        let Ok(outcome) = self.outcome.lock() else { return Ok(None) };
        if wait {
            return Ok(outcome.recv().ok());
        }
        match outcome.try_recv() {
            Ok(end) => Ok(Some(end)),
            Err(TryRecvError::Empty) => Err(()),
            Err(TryRecvError::Disconnected) => Ok(None),
        }
    }
}

/// Whether twice what another build of `model` takes at its most fits into the `free` memory; not where
/// nobody knows how much is free. Measured on eight designs with solidcore's bodies, a build took at most
/// what the program takes by itself, and [`TIMES_THE_BODIES`] what the bodies of all its steps do. The design
/// itself, `given` bytes as it is handed over, is held as that message, as the design and in the answer, by
/// both processes.
fn room_for(model: &Model, given: usize, free: Option<u64>) -> bool {
    const THE_PROGRAM: u64 = 256 << 20;
    const TIMES_THE_BODIES: u64 = 7;
    const TIMES_THE_DESIGN: u64 = 6;
    let bodies = (model.bodies_bytes() as u64).saturating_mul(TIMES_THE_BODIES);
    let takes = (given as u64).saturating_mul(TIMES_THE_DESIGN).saturating_add(bodies).saturating_add(THE_PROGRAM);
    free.is_some_and(|free| free >= takes.saturating_mul(2))
}

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on the one thread these builds share, after those asked for before it: two windows never
/// have two at once, and a thread for each would leave its memory with the allocator.
fn beside(job: Job) -> Result<(), String> {
    static WORKER: OnceLock<Result<Mutex<Sender<Job>>, String>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (send, jobs) = std::sync::mpsc::channel::<Job>();
        let work = move || {
            solidcraft_kernel::alone(move || {
                for job in jobs {
                    // A build that falls over says so by leaving no outcome.
                    let _ = catch_unwind(AssertUnwindSafe(job));
                }
            });
        };
        solidcraft_kernel::kernel_thread("kernel-trial").spawn(work).map(|_| Mutex::new(send)).map_err(|e| e.to_string())
    });
    let worker = worker.as_ref().map_err(Clone::clone)?;
    worker.lock().unwrap_or_else(PoisonError::into_inner).send(job).map_err(|e| e.to_string())
}

/// What becomes of `of`, which the window shows on solidcore as `here`, built on `kernel`; `None` where
/// it was stopped. What an earlier build found of the design as it was `opened` is not found again.
#[allow(clippy::too_many_arguments)]
fn outcome_of(
    start: &StartApart,
    kernel: &WorkKernel,
    opened: Built<'_>,
    of: &Document,
    here: &Model,
    free: Option<u64>,
    validation: solidcraft_kernel::Validation,
    quality: DisplayQuality,
    watched: &Progress,
) -> Option<Outcome> {
    let state = here.state();
    let asked = Asked { kernel, validation, opened, now: Built(of, &state) };
    if let Some(instead) = asked.known() {
        return Some(Outcome::Stays(RunsOn::solidcore_instead(instead)));
    }
    let answer = apart::built(start, kernel, of, here, validation, |given| room_for(here, given, free), watched);
    if watched.is_cancelled() {
        return None;
    }
    let on = RunsOn::only(kernel.clone());
    let end = match answer {
        Err(why) => {
            log::warn!("the design's build on {} beside the window gave no answer: {why}", kernel.name());
            None
        }
        Ok(Answer::NoRoom) => Some(Outcome::NoRoom),
        Ok(Answer::Cant(steps)) => {
            let instead = InsteadOf { kernel: kernel.name(), version: kernel.version(), known: false, steps, bodies: Vec::new() };
            Some(Outcome::Stays(RunsOn::solidcore_instead(instead)))
        }
        Ok(Answer::Built { doc, model }) => on.clone().run(|| {
            let there = Arc::new(doc.clone().map_or_else(|| Document { runs_on: on, ..of.clone() }, |doc| *doc));
            // Compared as the design takes it: the refresh solves the joints on this kernel, and builds again
            // what reads where a part is placed.
            let ahead = taken_ahead(there.clone(), &model);
            let taken = ahead.as_ref().unwrap_or(&model);
            if let Some(stays) = instead_of_moving(kernel, &there, taken, here) {
                return Some(Outcome::Stays(stays));
            }
            taken.state().warm_display_at(quality, || !watched.is_cancelled());
            Some(Outcome::Moves(Box::new(Moved { doc: doc.map(|doc| *doc), model: *model, ahead })))
        }),
    };
    // Not in the run above: the cache keeps its entries by the kernel the thread runs on, and they are
    // looked for on solidcore.
    if let Some(Outcome::Stays(stays)) = &end
        && let Some(instead) = stays.instead_of()
    {
        asked.keep(instead);
    }
    end
}

impl Session {
    /// Whether the design is still to be built on the designs' own kernel beside the window.
    pub fn kernel_trial_pending(&self) -> bool {
        self.kernel_trial.is_some() || self.back_on_solidcore().is_some()
    }

    /// The kernel the design moved to, where Undo or Redo went to a step solidcore built. Nothing says
    /// that it comes out on that kernel: it stays on solidcore, and is built there again beside the window.
    fn back_on_solidcore(&self) -> Option<&WorkKernel> {
        let on = &self.doc.runs_on;
        self.moved_to.as_ref().filter(|_| on.name() == Some(WorkKernel::solidcore().name()) && on.instead_of().is_none())
    }

    /// Lets that build go, whether it runs or not: the design stays on solidcore until it is opened
    /// again, which tries again.
    pub fn cancel_kernel_trial(&mut self) {
        self.end_kernel_trial();
        self.moved_to = None;
    }

    /// How far that build is, while it runs.
    pub fn kernel_trial_progress(&self) -> Option<&Arc<Progress>> {
        self.kernel_trial.as_ref()?.build.as_ref().filter(|build| build.runs()).map(|build| &build.progress)
    }

    /// For each of the window's frames: stops that build where the design was edited since it began, or
    /// while it runs and the person has something else built (`busy`). It begins again once the window
    /// is idle.
    ///
    /// Where Redo went to a step the designs' kernel built, there is nothing left to build.
    pub fn rest_kernel_trial(&mut self, busy: bool) {
        if self.kernel_trial.as_ref().is_some_and(|trial| self.doc.runs_on.name() == Some(trial.kernel.name())) {
            self.end_kernel_trial();
        }
        let doc = &self.doc;
        if let Some(trial) = &mut self.kernel_trial
            && let Some(build) = &mut trial.build
            && (!build.is_of(doc) || (busy && build.runs()))
        {
            end_build(trial.build.take());
        }
    }

    /// Stops the build at once, and lets go of it and of the design as it was opened.
    fn end_kernel_trial(&mut self) {
        if let Some(mut trial) = self.kernel_trial.take() {
            end_build(trial.build.take());
            free_beside(trial);
        }
    }

    /// For the window once it is idle, with nothing selected and no tool open: starts the build on the
    /// designs' own kernel, for drawing at `quality`, and takes it up once it has ended. `wake` is called
    /// then. Nothing is built before a change alters a shape, and then only once the design stayed as it
    /// is for `pause`: who works steadily doesn't start one build after another. One edited since the
    /// build began is built again as it is now, after such a pause. Returns whether the window is to call again without being woken.
    ///
    /// It waits for the rebuild of another version's saved model ([`Session::settle_recheck`]), and does
    /// nothing during a live edit or an open sketch, nor while the design leaves steps out ([`leaves_steps_out`]) or once
    /// it was opened or changed within some folders only.
    pub fn tick_kernel_trial(&mut self, quality: DisplayQuality, pause: std::time::Duration, wake: Arc<dyn Fn() + Send + Sync>) -> bool {
        self.settle_kernel_trial(false);
        if self.kernel_trial_held() {
            return self.kernel_trial.as_ref().is_some_and(|trial| trial.altered);
        }
        if self.kernel_trial.is_none()
            && let Some(kernel) = self.back_on_solidcore().cloned()
        {
            self.kernel_trial = Some(KernelTrial { altered: true, ..KernelTrial::on(kernel, self) });
        }
        let Some(mut trial) = self.kernel_trial.take() else { return false };
        let altered = trial.altered(&self.doc, &self.model.state());
        if trial.build.is_none() && (leaves_steps_out(&self.doc) || self.changed_in_scope) {
            // The change that builds those steps again brings the window back here.
            self.kernel_trial = Some(trial);
            return false;
        }
        let waits = trial.since.elapsed() < pause;
        if trial.build.is_none() && (!altered || waits) {
            self.kernel_trial = Some(trial);
            return altered;
        }
        if trial.build.is_none() {
            if trial.too_large.as_ref().is_some_and(|doc| Arc::ptr_eq(doc, &self.doc)) {
                self.kernel_trial = Some(trial);
                return false;
            }
            trial.build = Build::start(&trial, self, quality, wake);
            if trial.build.is_none() {
                return false;
            }
        }
        self.kernel_trial = Some(trial);
        false
    }

    fn kernel_trial_held(&self) -> bool {
        self.live_links.is_some() || self.active_sketch.is_some() || self.provisional || self.recheck.is_some()
    }

    /// Takes up a build that has ended (with `wait`, once it has).
    pub(crate) fn settle_kernel_trial(&mut self, wait: bool) {
        if self.kernel_trial_held() {
            return;
        }
        self.rest_kernel_trial(false);
        let Some(trial) = self.kernel_trial.as_ref() else { return };
        let Some(build) = trial.build.as_ref() else { return };
        let Ok(end) = build.ended(wait) else { return };
        let kernel = trial.kernel.clone();
        if let (Some(Outcome::NoRoom), Some(trial)) = (&end, &mut self.kernel_trial) {
            log::info!("the design is not built on {} beside the window: too little memory is free", kernel.name());
            (trial.build, trial.too_large) = (None, Some(self.doc.clone()));
            return;
        }
        self.end_kernel_trial();
        match end {
            Some(Outcome::NoRoom) => {}
            None => {
                log::info!("the design stays on solidcore: its build on {} did not end", kernel.name());
                self.moved_to = None;
            }
            Some(Outcome::Stays(runs_on)) => {
                let was = self.doc.clone();
                self.opened_on(runs_on);
                self.steps_as_the_design(&was, false);
            }
            Some(Outcome::Moves(moved)) => {
                // It is no change of the user's: rows checked before stay checked.
                let _ = self.keeping_row_checks(false, |s| {
                    s.move_to_its_kernel(kernel, *moved);
                    Ok(())
                });
            }
        }
    }

    /// The design moves to `kernel`, as it is now: only that was built there. The undo and redo steps stay
    /// on the kernel that built them, with what it built: Undo and Redo give back every body they gave before.
    /// One of them that solidcore built is built on `kernel` once the design is back there
    /// ([`Session::back_on_solidcore`]).
    fn move_to_its_kernel(&mut self, kernel: WorkKernel, moved: Moved) {
        let clean = !self.document_differs();
        let was = self.doc.clone();
        let on = RunsOn::only(kernel.clone());
        self.opened_on(on.clone());
        self.moved_to = Some(kernel);
        if let Some(mut doc) = moved.doc {
            // Named after the file a save gave it meanwhile, as the design is now.
            doc.name.clone_from(&self.doc.name);
            self.set_doc(doc);
            self.commit_design_token();
            if clean {
                self.saved = self.doc.clone();
            }
        }
        self.steps_as_the_design(&was, true);
        on.run(|| self.take_model(moved.model, moved.ahead.as_ref()));
    }

    /// The undo and redo steps that hold the design itself (a body hidden or shown), which `was` until
    /// now, go with it; what they had built of it too, unless it is `built_anew`.
    fn steps_as_the_design(&mut self, was: &Arc<Document>, built_anew: bool) {
        for step in self.undo.iter_mut().chain(&mut self.redo).filter(|step| Arc::ptr_eq(&step.doc, was)) {
            step.doc = self.doc.clone();
            if built_anew {
                step.evaluated = None;
            }
        }
    }
}
