//! A compute worker of its own for history commands evaluated ahead of the page: undo and redo,
//! the history marker, features suppressed, reordered or deleted, parameters changed
//! (`deferred.rs` in the UI crate, [`solidcraft_engine::browser_ahead`]). The desktop computes
//! these on a thread while the window goes on; the browser has none, so the page sends them here
//! and goes on drawing. Not the Form CAD worker: a long evaluation would hold up its checks, and
//! this one keeps its session (and with it its evaluation cache) from one request to the next.
//!
//! Anything that goes wrong (the worker can't start, fails, takes too long, sends what isn't a
//! reply) answers `None`, and the page evaluates the command itself, as it did before.
use std::cell::RefCell;
use std::sync::mpsc::Sender;

use solidcraft_engine::Evaluated;
use solidcraft_web::{Kind, frame, read};

use crate::form_check_worker::Port;

/// Longest the page waits for one evaluation before computing it itself.
const TIMEOUT_MS: f64 = 10.0 * 60_000.0;

struct Job {
    id: u64,
    /// Until the worker is ready to take it.
    request: Option<Vec<u8>>,
    done: Sender<Option<Evaluated>>,
    deadline: f64,
}

#[derive(Default)]
struct State {
    port: Option<Port>,
    ready: bool,
    job: Option<Job>,
    last_id: u64,
}

pub(crate) struct AheadWorker {
    state: RefCell<State>,
    ctx: egui::Context,
}

fn now() -> Option<f64> {
    web_sys::window().and_then(|w| w.performance()).map(|p| p.now()).filter(|t| t.is_finite())
}

impl AheadWorker {
    pub(crate) fn new(ctx: &egui::Context) -> Self {
        Self { state: RefCell::default(), ctx: ctx.clone() }
    }

    /// Each frame: take the worker's reply, or give up on it.
    pub(crate) fn poll(&self) {
        let mut state = self.state.borrow_mut();
        if state.port.is_none() {
            return;
        }
        if let Err(error) = state.progress() {
            log::warn!("history worker: {error}; the page evaluates the command itself");
            state.port = None;
            state.ready = false;
            if let Some(job) = state.job.take() {
                let _ = job.done.send(None);
            }
            self.ctx.request_repaint();
        }
    }
}

impl State {
    fn progress(&mut self) -> Result<(), String> {
        let clock = now().ok_or("no clock")?;
        let port = self.port.as_ref().ok_or("disconnected")?;
        if let Some(message) = port.receive() {
            let message = message?;
            match read(&message)? {
                (Kind::Ready, _, _) if !self.ready => self.ready = true,
                (Kind::Aheaded, id, payload) if self.ready => {
                    let job = self.job.take().filter(|job| job.id == id && job.request.is_none()).ok_or("a reply to no request")?;
                    let evaluated = solidcraft_engine::browser_ahead::evaluated(payload);
                    if let Err(error) = &evaluated {
                        log::warn!("history worker: {error}");
                    }
                    let _ = job.done.send(evaluated.ok());
                }
                // The worker could not evaluate it (the request is the page's to compute).
                (Kind::Failed, _, _) if self.ready => {
                    let job = self.job.take().ok_or("a failure for no request")?;
                    let _ = job.done.send(None);
                }
                _ => return Err("unexpected message".into()),
            }
        }
        if self.job.as_ref().is_some_and(|job| clock >= job.deadline) {
            return Err("timed out".into());
        }
        if self.ready
            && let Some(request) = self.job.as_mut().and_then(|job| job.request.take())
            && !port.post(&request)
        {
            return Err("could not send the request".into());
        }
        Ok(())
    }
}

impl solidcraft_ui_egui::deferred::BrowserAheadHost for AheadWorker {
    fn submit_ahead(&self, request: Vec<u8>, done: Sender<Option<Evaluated>>) -> bool {
        let mut state = self.state.borrow_mut();
        if state.job.is_some() {
            return false;
        }
        let Some(clock) = now() else { return false };
        let Some(id) = state.last_id.checked_add(1) else { return false };
        let Ok(request) = frame(Kind::Ahead, id, &request) else { return false };
        if state.port.is_none() {
            match Port::open(&self.ctx) {
                Ok(port) => state.port = Some(port),
                Err(error) => {
                    log::warn!("history worker: {error}");
                    return false;
                }
            }
        }
        state.last_id = id;
        state.job = Some(Job { id, request: Some(request), done, deadline: clock + TIMEOUT_MS });
        self.ctx.request_repaint();
        true
    }
}
