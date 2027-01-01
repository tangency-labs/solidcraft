//! One call of scx: how much work it may do, and how it is stopped.

use std::sync::Arc;

use scx_brep::Document;
use scx_brep::op::{Cx, PlainCx};
use scx_num::budget::Stop;
use solidcraft_kernel_api::{BackendError, watch};

/// The most work one call of scx may do, in scx's units: a call that runs away ends in an error.
const WORK_BUDGET: u64 = 1 << 30;

/// `call` run with a context for one call of scx over `doc`, unless the work it is for was
/// cancelled. A cancel while it runs sets the flag scx asks as it works, so the call ends at scx's
/// next look at it. Whatever a cancelled call still gives is not used: a read of the neutral model
/// comes back whole, with the stop as one body's error.
pub(crate) fn with_cx<T>(what: &str, doc: &Document, call: impl FnOnce(&mut Cx<'_>) -> Result<T, BackendError>) -> Result<T, BackendError> {
    let stop = Arc::new(Stop::new());
    // Kept to the end of the call: the watch holds the hook weakly.
    let _hook = watch::current().map(|watch| {
        let flag = stop.clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || flag.set());
        watch.on_cancel(&hook);
        hook
    });
    let cancelled = || stop.is_set() || watch::cancelled();
    if cancelled() {
        return Err(BackendError::Cancelled(what.to_owned()));
    }
    let made = call(&mut PlainCx::with_budget(WORK_BUDGET).cx_stopping(doc, &stop));
    if cancelled() { Err(BackendError::Cancelled(what.to_owned())) } else { made }
}
