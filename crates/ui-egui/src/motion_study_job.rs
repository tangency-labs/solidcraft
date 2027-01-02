//! A Motion Study step solving beside the window. Solving a step follows the study's driven joints
//! from where the design has them, which on a mechanism with many closed loops (a radial engine's
//! crank late in its turn) takes seconds; on the window's thread that froze the app for as long.
//! The dialog makes the study on its copy (quick), hands the copy to a worker ([`Solve::start`]),
//! and keeps showing the last pose that landed until the worker answers; the answer is shown on
//! the next frame. While it runs, the solve is a row of the operations panel (the step it solves
//! of how many) whose X stops it: the loops stop at their next check, nothing is shown, and the
//! step is not solved again until the step, the keys or the design change.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use solidcraft_engine::Session;
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::doc::{Document, Mat};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs_motion::{Mo, Played, StudyPose};

/// The operations-panel row's key: one Motion Study dialog is open at a time, and the steps it
/// solves one after another during playback keep one row.
pub(crate) const KEY: &str = "motion_study";

/// How often the dialog looks for the answer while a step solves.
pub(crate) const POLL: std::time::Duration = std::time::Duration::from_millis(30);

/// How long a step solves before it shows as an operation: a quick step (most of them) does not
/// flash a row on every frame of playback.
pub(crate) const SHOWN_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

type Answer = Arc<Mutex<Option<Result<(StudyPose, Played), String>>>>;

/// A step of the dialog's study solving on a worker.
pub struct Solve {
    /// The step it solves, of how many.
    pub(crate) step: u32,
    pub(crate) total: u32,
    /// The dialog's key for the study and the design it solves (see `motion_study_rows`): an
    /// answer for another is not shown.
    pub(crate) key: u64,
    /// The design of the dialog's copy the step was played from: where the step leaves it is kept
    /// for the next step only while that copy is the dialog's.
    pub(crate) origin: Arc<Document>,
    progress: Arc<Progress>,
    answer: Answer,
    started: web_time::Instant,
}

impl std::fmt::Debug for Solve {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Solve").field("step", &self.step).field("total", &self.total).field("key", &self.key).finish_non_exhaustive()
    }
}

/// Fills the answer with a failure if the worker ends without one, so the dialog never waits on a
/// worker that is gone.
struct Unanswered(Answer);

impl Drop for Unanswered {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.lock()
            && slot.is_none()
        {
            *slot = Some(Err("the step stopped solving".to_string()));
        }
    }
}

impl Solve {
    /// Solve `step` of the study `study` on `sc` (the dialog's copy with the study made on it),
    /// showing the result over `base` from where `design` has the parts
    /// ([`crate::dialogs_motion::play_pose`]). In the browser, which has no threads, the step is
    /// solved here and its answer waits for the next frame like a worker's.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        sc: Session,
        study: Value,
        step: u32,
        total: u32,
        key: u64,
        origin: Arc<Document>,
        design: Arc<Document>,
        base: BTreeMap<u64, Mat>,
    ) -> Solve {
        let progress = Arc::new(Progress::default());
        let answer: Answer = Arc::default();
        let job = Solve { step, total, key, origin, progress: progress.clone(), answer: answer.clone(), started: web_time::Instant::now() };
        let work = move || {
            let unanswered = Unanswered(answer);
            let pose = solidcraft_engine::doc::progress::watch(progress, || crate::dialogs_motion::play_pose(sc, &study, step, &design, &base));
            if let Ok(mut slot) = unanswered.0.lock() {
                *slot = Some(pose);
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Err(e) = solidcraft_engine::kernel::kernel_thread("motion study").spawn(work) {
                // The closure, and the answer's guard in it, went with the error: say why.
                if let Ok(mut slot) = job.answer.lock() {
                    *slot = Some(Err(format!("could not start solving the step: {e}")));
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        work();
        job
    }

    /// The answer, once the worker has given it (taken: it is shown once).
    pub(crate) fn take_answer(&self) -> Option<Result<(StudyPose, Played), String>> {
        self.answer.lock().ok()?.take()
    }

    /// Stop the solve at its next check; its answer is not shown.
    pub(crate) fn cancel(&self) {
        self.progress.cancel();
    }

    pub(crate) fn cancelling(&self) -> bool {
        self.progress.is_cancelled()
    }

    /// Whether it has run long enough to show as an operation.
    pub(crate) fn long(&self) -> bool {
        self.started.elapsed() >= SHOWN_AFTER
    }
}

impl Drop for Solve {
    /// A solve nobody waits for any more (the dialog closed, another step was picked) stops
    /// rather than running on unseen.
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// What [`beside`] works out, once it is there.
pub(crate) type Beside<T> = Arc<Mutex<Option<Result<T, String>>>>;

/// `work` on a thread of its own (in the browser, which has none, here). A worker that ends without an answer fails.
pub(crate) fn beside<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Beside<T> {
    struct Ended<T>(Beside<T>);
    impl<T> Drop for Ended<T> {
        fn drop(&mut self) {
            if let Ok(mut slot) = self.0.lock()
                && slot.is_none()
            {
                *slot = Some(Err("the work beside the window stopped".to_string()));
            }
        }
    }
    let slot: Beside<T> = Arc::default();
    let ended = Ended(slot.clone());
    let run = move || {
        let out = work();
        if let Ok(mut slot) = ended.0.lock() {
            *slot = Some(out);
        }
    };
    // (not started: the closure goes, and says so in the slot)
    #[cfg(not(target_arch = "wasm32"))]
    drop(solidcraft_engine::kernel::kernel_thread("motion study").spawn(run));
    #[cfg(target_arch = "wasm32")]
    run();
    slot
}

/// The step the open Motion Study dialog is solving, if any.
pub(crate) fn solving(app: &SolveApp) -> Option<&Solve> {
    let Some(Kind::Motion(Mo::MotionStudy { preview, .. })) = app.dialog.as_ref().map(|d| &d.kind) else { return None };
    preview.solving.as_deref()
}

/// Stop the step the dialog is solving (its operations row's X), and its playback: the pose that
/// landed last stays shown. `false` when no step is solving.
pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let Some(Kind::Motion(mo)) = app.dialog.as_mut().map(|d| &mut d.kind) else { return false };
    crate::dialogs_motion::stop_solving(mo)
}

/// Draw frames until the dialog's step has been solved and shown.
#[cfg(test)]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    h.frames(1);
    let began = std::time::Instant::now();
    while solving(&h.app).is_some() && began.elapsed() < std::time::Duration::from_secs(120) {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(1);
    }
    h.frames(1);
}
