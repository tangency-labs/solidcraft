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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Found(Capabilities),
    Ready,
    PageFallback,
    TapWaiting,
    Matched(Capabilities),
    Restored(Capabilities),
    Choices { candidates: Vec<Capabilities>, refused: bool },
    Cancelled,
    Unavailable,
}

/// Called only by the user's Detect my pen button, within browser user activation.
pub type Request = Box<dyn Fn() -> Receiver<Reply>>;

#[derive(Default)]
pub struct Detector {
    pub request: Option<Request>,
    pub tap_request: Option<Request>,
    pub choose: Option<Box<dyn Fn(usize) -> Option<Capabilities>>>,
    pending: Option<Receiver<Reply>>,
    pub reply: Option<Reply>,
}

impl Detector {
    pub fn capabilities(&self) -> Option<Capabilities> {
        match self.reply.as_ref() {
            Some(Reply::Found(caps) | Reply::Matched(caps) | Reply::Restored(caps)) => Some(*caps),
            _ => None,
        }
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn restore(&mut self, receiver: Receiver<Reply>) {
        self.pending = Some(receiver);
    }

    pub fn start_tap(&mut self) {
        if self.pending.is_none()
            && let Some(request) = &self.tap_request
        {
            self.reply = None;
            self.pending = Some(request());
        }
    }

    pub fn choose(&mut self, index: usize) {
        if let Some(caps) = self.choose.as_ref().and_then(|choose| choose(index)) {
            self.reply = Some(Reply::Found(caps));
        }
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
        // A repaint can coalesce several browser updates. Consume the final result
        // in this frame rather than leaving it behind a stale tap prompt.
        let mut latest = None;
        loop {
            match pending.try_recv() {
                Ok(reply) => latest = Some(reply),
                Err(TryRecvError::Disconnected) => {
                    if matches!(latest.as_ref(), None | Some(Reply::TapWaiting)) {
                        latest = Some(Reply::Unavailable);
                    }
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if let Some(reply) = latest {
            let waiting = reply == Reply::TapWaiting;
            self.reply = if reply == Reply::Ready { None } else { Some(reply) };
            if !waiting {
                self.pending = None;
            }
        }
    }
}

/// Whole-sentence labels describe only features declared by the device.
pub fn label_key(caps: Capabilities) -> &'static str {
    match (u8::from(caps.barrel) + u8::from(caps.secondary_barrel), caps.eraser || caps.invert) {
        (0, false) => "ui.pen_tap_label_0",
        (1, false) => "ui.pen_tap_label_1",
        (2, false) => "ui.pen_tap_label_2",
        (0, true) => "ui.pen_tap_label_0_eraser",
        (1, true) => "ui.pen_tap_label_1_eraser",
        _ => "ui.pen_tap_label_2_eraser",
    }
}
