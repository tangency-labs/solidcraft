//! Control requests the window hands to another program that answers them later (a docked app):
//! the window goes on meanwhile, the program's progress shows in `control.pending` and in the
//! window, and `control.cancel` or the window's Stop asks the program to stop. Each is answered
//! once, by [`Delegations::answer`].

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;

use crate::{Cancel, ControlRequest, ControlResponse, Progress, Ticket};

/// Nobody asked it to stop.
const GOING: u8 = 0;
/// Asked to stop; its doer has not told its program yet.
const ASKED: u8 = 1;
/// Its doer told its program to stop.
const TOLD: u8 = 2;

/// A request another program does, waiting for its answer.
pub struct Delegated {
    key: u64,
    what: String,
    reply: Sender<ControlResponse>,
    ticket: Arc<Ticket>,
    stop: Arc<AtomicU8>,
}

impl Delegated {
    /// Names it among the open ones: the request's serial.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// What it does, for its row in the window.
    pub fn what(&self) -> &str {
        &self.what
    }

    /// How far it is, as its program last said.
    pub fn progress(&self) -> Option<Progress> {
        self.ticket.progress()
    }

    /// It was asked to stop and has not answered yet.
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire) != GOING
    }
}

/// The window's delegated requests.
#[derive(Default)]
pub struct Delegations {
    open: Vec<Delegated>,
}

impl Delegations {
    /// Hand `req` to another program, which answers it later. `wake` runs on the connection's
    /// thread when `control.cancel` asks it to stop, so the window takes the stop on its next frame
    /// ([`Self::take_stop`]). Returns its key.
    pub fn hand(&mut self, req: &ControlRequest, what: impl Into<String>, wake: impl Fn() + Send + Sync + 'static) -> u64 {
        let stop = Arc::new(AtomicU8::new(GOING));
        let asked = Arc::clone(&stop);
        req.ticket.delegated(move || {
            if asked.compare_exchange(GOING, ASKED, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                wake();
            }
        });
        self.open.push(Delegated { key: req.serial, what: what.into(), reply: req.reply.clone(), ticket: Arc::clone(&req.ticket), stop });
        req.serial
    }

    /// Its program says how far request `key` is. Returns whether it is open.
    pub fn report(&self, key: u64, progress: Progress) -> bool {
        self.find(key).map(|open| open.ticket.report(progress)).is_some()
    }

    /// The window's Stop on request `key`: asks its program to stop, as `control.cancel` does.
    /// Returns whether it is open.
    pub fn stop(&self, key: u64) -> bool {
        self.find(key).is_some_and(|open| open.ticket.cancel() == Cancel::Asked)
    }

    /// Whether request `key` was asked to stop since its doer last took it: true once, so the doer
    /// tells its program once.
    pub fn take_stop(&self, key: u64) -> bool {
        self.find(key).is_some_and(|open| open.stop.compare_exchange(ASKED, TOLD, Ordering::AcqRel, Ordering::Acquire).is_ok())
    }

    /// Answer request `key` with `reply` and close it. Returns whether it was open.
    pub fn answer(&mut self, key: u64, reply: ControlResponse) -> bool {
        let Some(index) = self.open.iter().position(|open| open.key == key) else { return false };
        // The connection may have gone; its reply then goes nowhere.
        let _ = self.open.remove(index).reply.send(reply);
        true
    }

    /// The open requests, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Delegated> {
        self.open.iter()
    }

    fn find(&self, key: u64) -> Option<&Delegated> {
        self.open.iter().find(|open| open.key == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicBool;

    /// A delegated request's cancel asks once, wakes the window, keeps it open with its progress,
    /// and its answer reaches the connection once.
    #[test]
    fn a_cancelled_delegated_request_stays_open_until_answered() {
        let (req, replies) = ControlRequest::new("engine.execute", json!({}));
        let woken = Arc::new(AtomicBool::new(false));
        let mut delegations = Delegations::default();
        let wake = Arc::clone(&woken);
        let key = delegations.hand(&req, "count", move || wake.store(true, Ordering::Release));
        assert!(delegations.report(key, Progress { done: 2.0, total: Some(10.0), message: None }));
        assert_eq!(req.ticket.progress().map(|p| p.done), Some(2.0));
        assert!(!delegations.take_stop(key));
        assert_eq!(req.ticket.cancel(), Cancel::Asked);
        assert!(woken.load(Ordering::Acquire));
        assert!(delegations.iter().all(Delegated::stopping));
        assert!(delegations.take_stop(key));
        assert!(!delegations.take_stop(key), "taken once");
        assert!(delegations.answer(key, json!({"ok": false, "error": "cancelled"})));
        assert!(!delegations.answer(key, json!({"ok": true})), "answered once");
        assert_eq!(replies.try_iter().count(), 1);
    }
}
