//! One dedicated worker per motion run. Dropping its port terminates even an
//! in-flight integration, without disturbing previews or the history worker.

use std::cell::RefCell;

use solidcraft_ui_egui::dialogs_motion::{BrowserMotion, BrowserMotionHost};
use solidcraft_web::{Kind, frame, read};

use crate::form_check_worker::Port;

pub(super) struct MotionWorker {
    ctx: egui::Context,
    pending: RefCell<Option<Pending>>,
}

struct Pending {
    port: Port,
    job: BrowserMotion,
    request: Option<Vec<u8>>,
    deadline: f64,
}

fn now() -> Result<f64, String> {
    web_sys::window().and_then(|w| w.performance()).map(|p| p.now()).filter(|t| t.is_finite()).ok_or("browser clock unavailable".into())
}

impl BrowserMotionHost for MotionWorker {
    fn submit(&self, mut job: BrowserMotion) -> Result<(), String> {
        // A replacement may be submitted in the same frame that invalidated its predecessor.
        let mut slot = self.pending.borrow_mut();
        if slot.as_ref().is_some_and(|p| !p.job.cancelled()) {
            return Err("a motion study is already running".into());
        }
        *slot = None;
        let request = Some(frame(Kind::Motion, 1, &job.take_request())?);
        *slot = Some(Pending { port: Port::open(&self.ctx)?, job, request, deadline: now()? + 60_000.0 });
        self.ctx.request_repaint();
        Ok(())
    }
}

impl MotionWorker {
    pub(super) fn new(ctx: &egui::Context) -> Self {
        Self { ctx: ctx.clone(), pending: RefCell::default() }
    }

    pub(super) fn poll(&self) {
        let Some(mut pending) = self.pending.take() else { return };
        if pending.job.cancelled() {
            return;
        }
        let message = pending.port.receive();
        let reply = (|| -> Result<Option<&[u8]>, String> {
            let clock = now()?;
            if let Some(incoming) = &message {
                let (kind, id, bytes) = read(incoming.as_deref().map_err(|e| *e)?)?;
                match (kind, id, pending.request.take()) {
                    (Kind::Ready, 0, Some(request)) if pending.port.post(&request) => {
                        pending.deadline = clock + 3_600_000.0;
                    }
                    (Kind::Simulated, 1, None) => return Ok(Some(bytes)),
                    _ => return Err("motion worker failed to process the study".into()),
                }
            }
            if clock >= pending.deadline {
                return Err("motion worker timed out".into());
            }
            Ok(None)
        })();
        match reply {
            Ok(None) => {
                self.pending.replace(Some(pending));
                self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Ok(Some(bytes)) => pending.job.finish(Ok(bytes)),
            Err(e) => pending.job.finish(Err(e)),
        }
    }
}
