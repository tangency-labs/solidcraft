//! The Measure panel's measurement, run beside the window (#40486): two faces with thousands of
//! edges take seconds, which froze the window until the distance was in. A measurement that is
//! ready within [`SolveApp::apply_off_thread`] shows in the same frame; a longer one runs on, and
//! the panel says so until it is taken in.

use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::progress::Progress;

use crate::SolveApp;
use crate::dialogs::measure_picks;

/// A measurement running beside the window. Dropped with the panel or for other picks, it is
/// asked to stop.
#[derive(Clone, Debug)]
pub struct Measuring(Arc<Running>);

#[derive(Debug)]
struct Running {
    /// Behind a lock only because the dialog that holds it can be cloned.
    rx: Mutex<Receiver<Value>>,
    progress: Arc<Progress>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl Measuring {
    /// The measurement once it is in; an error for one that ended without a result.
    pub(crate) fn take(&self) -> Option<Value> {
        match self.0.rx.lock().unwrap_or_else(PoisonError::into_inner).try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(failed()),
        }
    }
}

/// What the panel shows of `items`: their measurement, or the one still running.
pub(crate) enum Started {
    Done(Value),
    Running(Measuring),
}

/// Measure `items` ([`measure_picks`]): beside the window where the app works off its thread, here otherwise
/// (headless, on the web, or when no thread starts).
pub(crate) fn start(app: &SolveApp, items: &[Sel], asked: bool) -> Started {
    let Some(wait) = app.apply_off_thread else { return Started::Done(measure_picks(&app.session, items, asked)) };
    let progress = Arc::new(Progress::default());
    let Some(rx) = beside(app, items, asked, progress.clone()) else { return Started::Done(measure_picks(&app.session, items, asked)) };
    match rx.recv_timeout(wait) {
        Ok(result) => Started::Done(result),
        Err(RecvTimeoutError::Timeout) => Started::Running(Measuring(Arc::new(Running { rx: Mutex::new(rx), progress }))),
        Err(RecvTimeoutError::Disconnected) => Started::Done(failed()),
    }
}

fn failed() -> Value {
    json!({ "error": tr!("ui.properties.measuring_failed") })
}

/// Measure `items` on a copy of the session, on a worker watched by `progress`.
#[cfg(not(target_arch = "wasm32"))]
fn beside(app: &SolveApp, items: &[Sel], asked: bool, progress: Arc<Progress>) -> Option<Receiver<Value>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (mut copy, items) = (app.session.scratch(), items.to_vec());
    // Measured as the window's own session shows it: a cut face where the section on show cuts,
    // parts where a move or a joint drag shows them.
    copy.cut_as(&app.session);
    copy.pending_poses.clone_from(&app.session.pending_poses);
    copy.drag_preview.clone_from(&app.session.drag_preview);
    // Tests hold the result until let go, so they know the panel is still measuring.
    #[cfg(test)]
    let gate = app.apply_gate.clone();
    std::thread::Builder::new()
        .name("measure".into())
        .spawn(move || {
            let result = solidcraft_engine::doc::progress::watch(progress, || measure_picks(&copy, &items, asked));
            #[cfg(test)]
            if let Some(gate) = gate
                && let Ok(gate) = gate.lock()
            {
                let _ = gate.recv();
            }
            let _ = tx.send(result);
        })
        .ok()?;
    Some(rx)
}

/// No threads on the web: measured in place.
#[cfg(target_arch = "wasm32")]
fn beside(_app: &SolveApp, _items: &[Sel], _asked: bool, _progress: Arc<Progress>) -> Option<Receiver<Value>> {
    None
}
