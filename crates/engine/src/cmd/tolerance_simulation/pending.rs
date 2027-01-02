//! One unfinished run per session. A client gets a cursor, never mutable samples or counters.

use std::sync::atomic::{AtomicU32, Ordering};

use solidcraft_doc::progress;
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_feature_tolerance::study::simulation::Progress;
use solidcraft_feature_tolerance::study::simulation::Run;

use super::{CMD, EngineError, Plan, Result, Session, Simulation, Study, TrialCounts, Value, bad, batch_counts, simulation_error};
use crate::schema::tolerance_simulation::{SimulationProgress, ToleranceSimulationParams};

pub(super) struct Request<'a> {
    pub definition: &'a Value,
    pub study: &'a Study,
    pub targets: Vec<Option<f64>>,
    pub plan: Plan,
}

pub(crate) struct Pending {
    token: u32,
    definition: Value,
    targets: Vec<Option<f64>>,
    plan: Plan,
    last: TrialCounts,
    work: Work,
}

enum Work {
    Cooperative(Box<Run>),
    #[cfg(not(target_arch = "wasm32"))]
    Background(worker::Worker),
}

pub(super) enum Step {
    Done(Simulation),
    Progress(SimulationProgress),
}

/// Check the requested mode before consuming a cursor. An invalid poll can be corrected
/// with the same token. Changed study inputs still invalidate the run.
pub(super) fn take(s: &mut Session, options: &ToleranceSimulationParams, definition: &Value, plan: Plan) -> Result<Option<Box<Pending>>> {
    if options.progress && (options.batch.is_some() || options.resume.is_some() || options.cancel) {
        return Err(bad(CMD, "use progress only to start a run without batch, resume or cancel"));
    }
    if options.cancel && options.batch.is_some() {
        return Err(bad(CMD, "omit batch when cancelling a simulation"));
    }
    if options.batch.is_some_and(|n| !(1..=1024).contains(&n)) {
        return Err(bad(CMD, "batch must be 1 to 1024"));
    }
    match (options.resume, s.tolerance_run.as_deref()) {
        (Some(token), Some(job)) if job.token == token => {
            #[cfg(not(target_arch = "wasm32"))]
            if options.batch.is_some() && matches!(job.work, Work::Background(_)) {
                return Err(bad(CMD, "a background run chooses its own batches"));
            }
            Ok(s.tolerance_run.take())
        }
        (Some(_), _) => Err(bad(CMD, "no matching run in this session: use the latest token or repeat the inputs with cancel: true without resume")),
        // A lost reply leaves no usable token. Only an explicit cancellation of the same inputs
        // may take the run without one. A stale token never falls back to this path.
        (None, Some(job)) if options.cancel && job.definition == *definition && job.plan == plan => Ok(s.tolerance_run.take()),
        (None, _) if options.cancel => Err(bad(CMD, "no unfinished simulation matches these inputs in this session")),
        (None, Some(_)) => Err(bad(CMD, "resume the unfinished simulation or repeat its inputs with cancel: true without resume or batch")),
        (None, None) => Ok(None),
    }
}

impl Request<'_> {
    pub(super) fn advance(self, s: &mut Session, previous: Option<Box<Pending>>, options: &ToleranceSimulationParams) -> Result<Step> {
        if progress::cancelled() {
            return Err(EngineError::Cancelled(CMD.into()));
        }
        let (batch, cancel) = (options.batch, options.cancel);
        let mut job = if let Some(job) = previous {
            if job.definition != *self.definition || job.plan != self.plan || job.targets != self.targets || job.work.study() != self.study {
                return Err(bad(CMD, "simulation input changed: start again"));
            }
            job
        } else {
            let run = Run::new(self.study, &self.plan).map_err(simulation_error)?;
            if batch.is_none() && !options.progress {
                return synchronous(run, self.plan).map(Step::Done);
            }
            let work = Work::start(run, batch.is_some())?;
            Box::new(Pending {
                token: 0,
                definition: self.definition.clone(),
                targets: self.targets,
                plan: self.plan,
                last: TrialCounts::default(),
                work,
            })
        };
        let (work, progress) = match job.work {
            Work::Cooperative(mut run) => {
                let size = batch.unwrap_or(run.slice()).min(run.slice());
                if !cancel && run.advance(size, &progress::cancelled).map_err(simulation_error)? {
                    return finished(*run).map(Step::Done);
                }
                let progress = run.progress();
                (Work::Cooperative(run), progress)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Work::Background(mut worker) => {
                // Always hand the caller a cursor before collecting a result, even for tiny studies.
                if job.token != 0
                    && !cancel
                    && let Some(result) = worker.finished()?
                {
                    return Ok(Step::Done(result));
                }
                let progress = worker.progress()?;
                (Work::Background(worker), progress)
            }
        };
        job.work = work;
        let now = progress.assembly;
        let last = job.last;
        let delta = TrialCounts {
            good: now.good - last.good,
            outside: now.outside - last.outside,
            not_assembled: now.not_assembled - last.not_assembled,
            unsolved: now.unsolved - last.unsolved,
        };
        let resume = if cancel {
            None
        } else {
            // Do not wrap: an old request must never advance a new study.
            static NEXT: AtomicU32 = AtomicU32::new(1);
            let id = NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)).map_err(|_| internal("no resume tokens left"))?;
            job.token = id;
            job.last = now;
            s.tolerance_run = Some(job);
            Some(id)
        };
        Ok(Step::Progress(SimulationProgress {
            status: if cancel { "cancelled" } else { "running" }.into(),
            trials: self.plan.trials,
            attempted: now.trials(),
            completed: now.trials(),
            cancelled: if cancel { self.plan.trials - now.trials() } else { 0 },
            measures_reduced: progress.reduced,
            measures_requested: self.study.closing_dimensions.len(),
            cumulative: batch_counts(now),
            batch: batch_counts(delta),
            resume,
        }))
    }
}

fn internal(reason: &str) -> EngineError {
    EngineError::Internal(CMD.into(), reason.into())
}

fn finished(run: Run) -> Result<Simulation> {
    run.finish().ok_or_else(|| internal("incomplete simulation"))
}

fn synchronous(mut run: Run, plan: Plan) -> Result<Simulation> {
    let result = loop {
        progress::item(Some((CMD, run.progress().assembly.trials() as usize, plan.trials as usize)));
        match run.advance(plan.batch, &progress::cancelled) {
            Ok(false) => continue,
            Ok(true) => break finished(run),
            Err(why) => break Err(simulation_error(why)),
        }
    };
    progress::item(None);
    result
}

impl Work {
    fn start(run: Run, cooperative: bool) -> Result<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        if !cooperative {
            return worker::Worker::start(run).map(Self::Background);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = cooperative;
        Ok(Self::Cooperative(Box::new(run)))
    }

    fn study(&self) -> &Study {
        match self {
            Self::Cooperative(run) => run.study(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Background(worker) => &worker.study,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod worker {
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    use std::thread::{Builder, JoinHandle};

    use solidcraft_feature_tolerance::study::simulation::SimulationRefusal;

    use super::{Ordering, Progress, Result, Run, Simulation, Study, internal, simulation_error};

    pub(super) struct Worker {
        pub study: Study,
        stop: Arc<AtomicBool>,
        latest: Arc<Mutex<Progress>>,
        thread: Option<JoinHandle<std::result::Result<Option<Simulation>, SimulationRefusal>>>,
    }

    impl Worker {
        pub fn start(mut run: Run) -> Result<Self> {
            let study = run.study().clone();
            let stop = Arc::new(AtomicBool::new(false));
            let latest = Arc::new(Mutex::new(Progress::default()));
            let (cancel, update) = (stop.clone(), latest.clone());
            let thread = Builder::new()
                .name("tolerance simulation".into())
                .spawn(move || {
                    loop {
                        let done = run.advance(run.slice(), &|| cancel.load(Ordering::Relaxed))?;
                        *update.lock().map_err(|_| SimulationRefusal::Cancelled)? = run.progress();
                        if done {
                            return Ok(run.finish());
                        }
                    }
                })
                .map_err(|e| internal(&e.to_string()))?;
            Ok(Self { study, stop, latest, thread: Some(thread) })
        }

        pub fn progress(&self) -> Result<Progress> {
            self.latest.lock().map(|p| *p).map_err(|_| internal("simulation progress unavailable"))
        }

        pub fn finished(&mut self) -> Result<Option<Simulation>> {
            if !self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
                return Ok(None);
            }
            let handle = self.thread.take().ok_or_else(|| internal("missing simulation worker"))?;
            let result = handle.join().map_err(|_| internal("simulation worker failed"))?.map_err(simulation_error)?;
            result.ok_or_else(|| internal("incomplete simulation")).map(Some)
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}
