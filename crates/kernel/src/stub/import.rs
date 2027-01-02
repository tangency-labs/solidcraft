//! The stub build's check of an import's parts. The stub reads no file and checks no part, so an
//! import's report carries no run ([`ImportChecks::default`]): nothing to check, nothing found,
//! nothing healed. The tests' runs (an ended run with what it found, a run its caller ends) are
//! kept as a kernel keeps them, so a window's handling of a run reads the same in this build.
//! Reading a STEP file or an import kept as records is refused: only a kernel makes its bodies.
// The refused reads answer without reading their arguments.
#![allow(unused_variables)]

use std::sync::{Arc, Condvar, Mutex, PoisonError};

use solidcraft_kernel_api::import::{ImportCheckProgress, ImportCheckRun, ImportCheckWait, ImportIssue, IssueKind, StepNode};
use solidcraft_kernel_api::import_records::{ImportRecords, RecordsDigest, SharedRecords, StepReadMode};

use crate::{Body, KernelError, Result, StepImport};

use super::NO_KERNEL;

/// The bodies of an import whose parts were healed, over the stub's body.
pub type ImportHeals = solidcraft_kernel_api::import::ImportHeals<Body>;
/// One body of an import replaced by its part healed, over the stub's body.
pub type HealedBody = solidcraft_kernel_api::import::HealedBody<Body>;

/// What a run found once it ended.
#[derive(Clone)]
struct Ended {
    issues: Arc<Vec<ImportIssue>>,
    heals: Option<Arc<ImportHeals>>,
}

/// A run: ended, or waiting for its caller to end it.
#[derive(Default)]
struct Run {
    ended: Mutex<Option<Ended>>,
    done: Condvar,
}

impl Run {
    fn ended(&self) -> Option<Ended> {
        self.ended.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// The check of an import's parts in the stub build: none runs for an import (the default), and
/// a test's run ends when its test says so. Copies share the one run.
#[derive(Clone, Default)]
pub struct ImportChecks(Option<Arc<Run>>);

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

impl ImportCheckRun for ImportChecks {
    fn issues(&self) -> Option<Arc<Vec<ImportIssue>>> {
        ImportChecks::issues(self)
    }

    fn wait(&self) -> Option<Arc<Vec<ImportIssue>>> {
        ImportChecks::wait(self)
    }

    fn is_running(&self) -> bool {
        ImportChecks::is_running(self)
    }
}

impl ImportChecks {
    /// Checks that have ended, finding `issues` and healing `bodies`: for callers' tests.
    #[doc(hidden)]
    pub fn ended_for_tests(issues: Vec<ImportIssue>, bodies: Vec<HealedBody>) -> ImportChecks {
        let heals = (!bodies.is_empty()).then(|| Arc::new(ImportHeals::new(bodies, Body::face_count)));
        let run = Run { ended: Mutex::new(Some(Ended { issues: Arc::new(issues), heals })), done: Condvar::new() };
        ImportChecks(Some(Arc::new(run)))
    }

    /// Checks still running until the returned function ends them, finding `issues`: for
    /// callers' tests of what happens while an import's check runs.
    #[doc(hidden)]
    pub fn running_for_tests() -> (ImportChecks, impl FnOnce(Vec<ImportIssue>) + Send) {
        let run = Arc::new(Run::default());
        let end = run.clone();
        (ImportChecks(Some(run)), move |issues: Vec<ImportIssue>| {
            *end.ended.lock().unwrap_or_else(PoisonError::into_inner) = Some(Ended { issues: Arc::new(issues), heals: None });
            end.done.notify_all();
        })
    }

    /// A guard that keeps runs from ending: the stub starts none, so it holds nothing.
    #[doc(hidden)]
    pub fn hold_open_for_tests() -> impl Drop {
        struct Held;
        impl Drop for Held {
            fn drop(&mut self) {}
        }
        Held
    }

    /// The checks ended stopped by a token: the stub's never are.
    pub fn stopped(&self) -> bool {
        false
    }

    /// No part was checked: an import's report in the stub build.
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// The checks are still running.
    pub fn is_running(&self) -> bool {
        self.issues().is_none()
    }

    /// The run's number: the stub's runs have none.
    pub fn run_id(&self) -> Option<u64> {
        None
    }

    /// How far the checks are: the stub's runs check no part.
    pub fn progress(&self) -> Option<ImportCheckProgress> {
        None
    }

    /// Ask the run to stop: the stub's runs check nothing to stop.
    pub fn cancel(&self) {}

    /// The run was asked to stop: never in the stub build.
    pub fn cancelling(&self) -> bool {
        false
    }

    /// Call `wake` once when the checks end: at once if a run has ended; a report with no run
    /// wakes nothing.
    pub fn on_end(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        if self.0.as_ref().is_some_and(|run| run.ended().is_some()) {
            wake();
        }
    }

    /// What the checks found, `None` while they run (nothing when there is no run).
    pub fn issues(&self) -> Option<Arc<Vec<ImportIssue>>> {
        match &self.0 {
            None => Some(Arc::default()),
            Some(run) => run.ended().map(|e| e.issues),
        }
    }

    /// The bodies the checks healed, once they have ended.
    pub fn heals(&self) -> Option<Arc<ImportHeals>> {
        self.0.as_ref().and_then(|run| run.ended()).and_then(|e| e.heals)
    }

    /// [`Self::heals`], waiting for the checks to end.
    pub fn wait_heals(&self) -> Option<Arc<ImportHeals>> {
        self.0.as_ref().and_then(|run| Self::wait_on(run).heals)
    }

    /// [`Self::issues`], waiting for the checks to end.
    pub fn wait(&self) -> Option<Arc<Vec<ImportIssue>>> {
        match &self.0 {
            None => Some(Arc::default()),
            Some(run) => Some(Self::wait_on(run).issues),
        }
    }

    /// [`Self::wait`] for a caller that may stop waiting: the stub's checks never run on
    /// past the import, so this is always [`ImportCheckWait::Finished`].
    pub fn wait_until(&self, _stop: impl FnMut() -> bool) -> ImportCheckWait {
        ImportCheckWait::Finished(self.wait().unwrap_or_default())
    }

    /// Make this thread's import checks wait to be run: the stub starts none, so nothing waits.
    pub fn defer_on_this_thread(_defer: bool) -> bool {
        false
    }

    /// Run the checks that wait on this thread: the stub has none, so none are left.
    pub fn run_deferred(_more: impl FnMut() -> bool) -> bool {
        false
    }

    /// Keep the checks that wait on this thread waiting: the stub has none, so none are left.
    pub fn hold_deferred() -> bool {
        false
    }

    fn wait_on(run: &Run) -> Ended {
        let mut g = run.ended.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(e) = g.as_ref() {
                return e.clone();
            }
            g = run.done.wait(g).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The stub's refusal of a STEP read.
fn unread<T>(what: &str) -> Result<T> {
    Err(KernelError::Failed(format!("{what}: {NO_KERNEL}")))
}

/// A STEP file's bodies, product tree and warnings: refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import(text: &str) -> Result<StepImport> {
    unread("STEP import")
}

/// [`step_import`] without the check of its parts: refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import_unchecked(text: &str) -> Result<StepImport> {
    unread("STEP import")
}

/// [`step_import`], shared: refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import_shared(text: &str) -> Result<Arc<StepImport>> {
    unread("STEP import")
}

/// [`step_import_shared`] of one body (`body_index`) or all: refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import_selection_shared(text: &str, body_index: Option<usize>) -> Result<Arc<StepImport>> {
    unread("STEP import")
}

/// [`step_import_selection_shared`] reading the text as `mode` says: refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import_selection_shared_mode(text: &str, body_index: Option<usize>, mode: StepReadMode) -> Result<Arc<StepImport>> {
    let _ = (text, body_index, mode);
    unread("STEP import")
}

/// The STEP text a design keeps, read as the design (`saved`: its product tree) was made from it:
/// refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import_of_design(
    text: &str,
    workers: Option<usize>,
    body_index: Option<usize>,
    mode: StepReadMode,
    saved: &[StepNode],
) -> Result<Arc<StepImport>> {
    unread("STEP import")
}

/// [`step_import_shared`] on `workers` threads: refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import_shared_with_workers(text: &str, workers: usize) -> Result<Arc<StepImport>> {
    unread("STEP import")
}

/// [`step_import_shared_with_workers`] choosing whether closed-shell surface models stay
/// surfaces: refused.
///
/// # Errors
/// Always: no kernel.
pub fn step_import_shared_with_workers_mode(text: &str, workers: usize, mode: StepReadMode) -> Result<Arc<StepImport>> {
    let _ = (text, workers, mode);
    unread("STEP import")
}

/// One body packaged directly as an import record, over the stub's body.
pub type NativeRecordBody<'a> = solidcraft_kernel_api::import_records::NativeRecordBody<'a, Body>;

/// The records' digest: refused. A kernel computes it from the records' serialised form.
///
/// # Errors
/// Always: no kernel.
pub fn records_digest(records: &ImportRecords) -> Result<&RecordsDigest> {
    unread("import records digest")
}

/// The records' serialised form: refused.
///
/// # Errors
/// Always: no kernel.
pub fn records_text(records: &ImportRecords) -> Result<String> {
    unread("import records")
}

/// The bodies an import kept as records makes: refused.
///
/// # Errors
/// Always: no kernel.
pub fn records_import(records: &ImportRecords) -> Result<StepImport> {
    unread("records import")
}

/// [`records_import`], shared: refused.
///
/// # Errors
/// Always: no kernel.
pub fn records_import_shared(records: &ImportRecords) -> Result<Arc<StepImport>> {
    unread("records import")
}

/// [`records_import_shared`] on `workers` threads: refused.
///
/// # Errors
/// Always: no kernel.
pub fn records_import_shared_with_workers(records: &ImportRecords, workers: usize) -> Result<Arc<StepImport>> {
    unread("records import")
}

/// Records and their import made from evaluated bodies: refused.
///
/// # Errors
/// Always: no kernel.
pub fn records_from_bodies(root_name: &str, bodies: &[NativeRecordBody<'_>]) -> Result<(SharedRecords, Arc<StepImport>)> {
    unread("records import")
}

/// `records` with `notes` added to their warnings, and their import: refused.
///
/// # Errors
/// Always: no kernel.
pub fn records_noted(records: ImportRecords, imp: &StepImport, notes: Vec<String>) -> Result<(ImportRecords, Arc<StepImport>)> {
    unread("records import")
}

/// The records with their gaps as tolerances: none, no kernel measures them.
#[must_use]
pub fn records_stating_their_gaps(_records: &ImportRecords, _most: f64) -> Option<SharedRecords> {
    None
}

/// A note about a body or the file for the records' warnings: its detail alone, since the stub
/// build makes no report of an import.
#[must_use]
pub fn record_note(_item: Option<u64>, _file: &str, _kind: IssueKind, _faces: usize, detail: &str) -> String {
    detail.to_string()
}

/// What [`import_trims`] lends a reader of exact bodies: the stub makes no trim curves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoTrims;

/// The trim curves an importer's exact bodies are made with: none in the stub build, which reads
/// no exact body.
#[must_use]
pub fn import_trims() -> &'static NoTrims {
    &NoTrims
}

/// The native system an IGES global section names: unknown (empty) in the stub build, which
/// reads no IGES file.
#[must_use]
pub fn iges_native_system_bytes(bytes: &[u8], decode: &dyn Fn(&[u8]) -> String) -> String {
    super::unanswered("iges_native_system_bytes", String::new())
}

/// The program that wrote an IGES file (`text`), as [`iges_native_system_bytes`] reads it.
pub fn iges_native_system(text: &str) -> String {
    super::unanswered("iges_native_system", String::new())
}

/// Let go of every recent STEP import: the stub keeps none.
#[doc(hidden)]
pub fn forget_recent_step_imports() {}

/// Run `f` as if the machine could spare `bytes` for a STEP import: the stub reads no STEP, so
/// `f` runs as it is.
pub fn step_with_memory_to_spare<R>(bytes: usize, f: impl FnOnce() -> R) -> R {
    f()
}

/// The largest STEP text a read takes: the stub reads none, so there is no parser to tell.
pub fn set_step_max_bytes(bytes: usize) {}

/// The largest IGES text a read takes: the stub reads none, so there is no parser to tell.
pub fn set_iges_max_bytes(bytes: usize) {}

/// Whether reading a `len`-byte STEP text may need more memory than the machine can spare: the
/// stub reads none, so it needs none.
///
/// # Errors
/// Never, in the stub build.
pub fn step_check_memory(len: usize) -> std::result::Result<(), solidcraft_kernel_api::record::step::p21::Error> {
    Ok(())
}

/// Check an emitted AP242 exchange for duplicate uncertainty names.
///
/// # Errors
/// The stub has no STEP reader.
pub fn step_check_uncertainty(text: &str, expected: crate::Ap242Edition) -> Result<()> {
    unread("STEP uncertainty check")
}

/// Keep this process's converted imports in `store`: the stub converts none, so none are kept or
/// found.
pub fn set_import_store(store: Option<Arc<dyn solidcraft_kernel_api::import::ImportStore>>) {}

/// Run `f` with `store` as this thread's import store: the stub converts no import, so `f` runs
/// as it would without one.
#[doc(hidden)]
pub fn with_import_store<R>(store: Arc<dyn solidcraft_kernel_api::import::ImportStore>, f: impl FnOnce() -> R) -> R {
    f()
}

/// Wait until every import read so far is kept: the stub reads none, so there is nothing to wait for.
pub fn wait_for_kept_imports() {}

/// [`wait_for_kept_imports`] for a program about to end: nothing to wait for in the stub build.
pub fn finish_kept_imports() {}

/// Text of drawn annotations. The stub build reads no STEP.
pub fn step_read_callout_text(text: &str) -> Result<Vec<solidcraft_kernel_api::step_export::CalloutEvidence>> {
    Err(KernelError::Failed(format!("STEP PMI: {NO_KERNEL}")))
}

/// The semantic PMI of `text`, the STEP file `bodies` were imported from.
///
/// # Errors
/// Always, in the stub build: it reads no STEP.
pub fn step_read_pmi(text: &str, bodies: &[crate::ImportedBody]) -> Result<solidcraft_kernel_api::step_export::ReadPmi> {
    Err(KernelError::Failed(format!("STEP PMI: {NO_KERNEL}")))
}

/// The annotations `text`, a STEP file, draws.
///
/// # Errors
/// Always, in the stub build: it reads no STEP.
pub fn step_read_drawings(text: &str) -> Result<solidcraft_kernel_api::record::step::drawing::Drawings> {
    Err(KernelError::Failed(format!("STEP drawings: {NO_KERNEL}")))
}

/// A STEP file being read a piece at a time: none in the stub build, which reads no STEP
/// ([`StepReading::new`] refuses).
pub struct StepReading(super::Never);

impl StepReading {
    /// Start reading `text`.
    ///
    /// # Errors
    /// Always, in the stub build: it reads no STEP.
    pub fn new(text: &str) -> Result<StepReading> {
        Err(KernelError::Failed(format!("reading a STEP file: {NO_KERNEL}")))
    }

    /// Start reading body `body_index` of `text` (or all).
    ///
    /// # Errors
    /// Always, in the stub build: it reads no STEP.
    pub fn new_selection(text: &str, body_index: Option<usize>) -> Result<StepReading> {
        Err(KernelError::Failed(format!("reading a STEP file: {NO_KERNEL}")))
    }

    /// Convert the next few solids; `false` once done.
    pub fn step(&mut self) -> bool {
        match self.0 {}
    }

    /// The solids converted and the solids in all.
    #[must_use]
    pub fn progress(&self) -> (usize, usize) {
        match self.0 {}
    }

    /// The import.
    ///
    /// # Errors
    /// The read's refusal.
    pub fn finish(self) -> Result<StepImport> {
        match self.0 {}
    }

    /// The import, shared.
    ///
    /// # Errors
    /// The read's refusal.
    pub fn finish_shared(self) -> Result<Arc<StepImport>> {
        match self.0 {}
    }
}
