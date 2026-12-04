//! An explicit device permission request supplied by the platform, separate from pointer input.
use std::sync::mpsc::{Receiver, TryRecvError};

/// Descriptor capabilities describe the digitizer, which can support more than one pen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub barrel: bool,
    pub secondary_barrel: bool,
    pub eraser: bool,
    pub invert: bool,
    pub in_range: bool,
    pub pressure: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Found(Capabilities),
    Cancelled,
    Unavailable,
}

/// Called only by the user's Detect my pen button, within browser user activation.
pub type Request = Box<dyn Fn() -> Receiver<Reply>>;

#[derive(Default)]
pub struct Detector {
    pub request: Option<Request>,
    pending: Option<Receiver<Reply>>,
    pub reply: Option<Reply>,
}

impl Detector {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn start(&mut self) {
        if self.pending.is_none()
            && let Some(request) = &self.request
        {
            self.reply = None;
            self.pending = Some(request());
        }
    }

    pub fn poll(&mut self) {
        let Some(pending) = &self.pending else { return };
        match pending.try_recv() {
            Ok(reply) => {
                self.reply = Some(reply);
                self.pending = None;
            }
            Err(TryRecvError::Disconnected) => {
                self.reply = Some(Reply::Unavailable);
                self.pending = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
}
