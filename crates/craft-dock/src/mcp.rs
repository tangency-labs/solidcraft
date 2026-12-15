//! Feature `mcp` (docs/docking-protocol.md, Agents): the guest's MCP tools, which the host offers
//! its own agents. The host lists them (`mcp.tools`) and calls one (`mcp.call`), cancelling it with
//! `core.cancel` and hearing its `core.progress`; the guest says when its tools change
//! (`mcp.tools_changed`).
//!
//! A guest serves its tools through [`Tools`]. Each call runs on a thread of its own, off the
//! app's window thread, so a tool may wait for the window to do its work.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::envelope::{Class, Failure, Progress};
use crate::protocol::codes::MCP_BUSY;
use crate::session::{Empty, messages};

/// Feature `mcp`: the guest's MCP tools, for the host's agents.
pub const MCP: (&str, u32) = ("mcp", 1);

/// `mcp.tools`'s result: MCP `Tool`s, as the guest's own MCP server lists them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolList {
    pub tools: Vec<Value>,
}

/// `mcp.call`'s params: tool `name` with `arguments`; `roots`, the folders the host's agent may
/// reach, to which the guest keeps every file the call reads or writes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub name: String,
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roots: Option<Vec<String>>,
}

messages! {
    /// The requests of feature `mcp`: the host's.
    pub enum HostRequest {
        "mcp.tools" (MCP) => Tools(Empty) -> ToolList,
        "mcp.call" (MCP) => Call(Call) -> Value,
    }
}

messages! {
    /// The notes of feature `mcp`: the guest's.
    pub enum GuestNote {
        "mcp.tools_changed" (MCP) => ToolsChanged(Empty),
    }
}

/// The guest's MCP tools. Calls may run at once, each on its own thread.
pub trait Tools: Send + Sync {
    /// Every tool (MCP `Tool`s).
    fn tools(&self) -> Vec<Value>;
    /// Run `call`: its MCP `CallToolResult`, or why it was not run (arguments refused:
    /// [`Failure::bad_params`]; stopped by a cancel: [`Failure::cancelled`]).
    fn call(&self, call: Call, running: &Running) -> Result<Value, Failure>;
}

/// A call while it runs: whether the host asked it to stop, and where its progress goes.
pub struct Running {
    req: u64,
    state: Arc<CallState>,
    events: Arc<dyn Fn(Event) + Send + Sync>,
}

impl Running {
    /// Whether the host asked the call to stop.
    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    /// Run `stop` once if the host asks the call to stop (at once, if it has asked already). It runs
    /// on the guest's own thread: it must not wait.
    pub fn on_cancel(&self, stop: impl FnOnce() + Send + 'static) {
        let mut stopper = self.state.stopper.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_cancelled() {
            drop(stopper);
            stop();
        } else {
            *stopper = Some(Box::new(stop));
        }
    }

    /// How far the call is, in its own unit; without `total` its size is unknown.
    pub fn progress(&self, done: f64, total: Option<f64>, message: Option<String>) {
        (self.events)(Event::Progress(Progress { req: self.req, done, total, message }));
    }
}

/// What a call running on its own thread tells the guest.
#[derive(Debug)]
pub enum Event {
    Progress(Progress),
    /// Call `req` ended: its answer.
    Done {
        req: u64,
        outcome: Result<Value, Failure>,
    },
}

#[derive(Default)]
struct CallState {
    cancelled: AtomicBool,
    stopper: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// Most calls a guest runs at once: each has a thread, and the host is untrusted.
pub const MAX_CALLS: usize = 16;

/// A guest's tools and the calls running now.
pub struct Served {
    tools: Arc<dyn Tools>,
    calls: HashMap<u64, Arc<CallState>>,
}

impl Served {
    pub fn new(tools: Arc<dyn Tools>) -> Self {
        Self { tools, calls: HashMap::new() }
    }

    /// `mcp.tools`.
    pub fn list(&self) -> ToolList {
        ToolList { tools: self.tools.tools() }
    }

    /// Start `mcp.call` request `req` on a thread of its own; `events` gets its progress and its
    /// end. `Err`: it was not started, the request's answer.
    pub fn start(&mut self, req: u64, call: Call, events: Arc<dyn Fn(Event) + Send + Sync>) -> Result<(), Failure> {
        if self.calls.len() >= MAX_CALLS {
            return Err(Failure::new(Class::Unavailable, MCP_BUSY, format!("{MAX_CALLS} tool calls are running already")));
        }
        let state = Arc::new(CallState::default());
        let running = Running { req, state: Arc::clone(&state), events: Arc::clone(&events) };
        let tools = Arc::clone(&self.tools);
        let name = format!("mcp.call {}", call.name.chars().take(64).collect::<String>());
        std::thread::Builder::new()
            .name(name)
            .spawn(move || {
                let outcome = tools.call(call, &running);
                events(Event::Done { req, outcome });
            })
            .map_err(|e| Failure::new(Class::Unavailable, MCP_BUSY, format!("no thread for the call: {e}")))?;
        self.calls.insert(req, state);
        Ok(())
    }

    /// The host asked call `req` to stop. Returns whether it is one of these calls.
    pub fn cancel(&mut self, req: u64) -> bool {
        let Some(state) = self.calls.get(&req) else { return false };
        state.cancelled.store(true, Ordering::SeqCst);
        let stop = state.stopper.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(stop) = stop {
            stop();
        }
        true
    }

    /// Call `req` ended.
    pub fn finished(&mut self, req: u64) {
        self.calls.remove(&req);
    }
}

// The app's tools reach the desktop's runner (eframe_guest) through its egui context; a page's
// runner serves no tools yet.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
struct Installed(Arc<dyn Tools>);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
struct Changed(bool);

#[cfg(not(target_arch = "wasm32"))]
fn installed_id() -> egui::Id {
    egui::Id::unique("craft_dock::mcp::installed")
}

#[cfg(not(target_arch = "wasm32"))]
fn changed_id() -> egui::Id {
    egui::Id::unique("craft_dock::mcp::changed")
}

/// For an app run by [`crate::eframe_guest::run`] with [`crate::eframe_guest::Options::mcp`]: serve
/// `tools` to the host. Called once, when the app is made.
#[cfg(not(target_arch = "wasm32"))]
pub fn serve(ctx: &egui::Context, tools: Arc<dyn Tools>) {
    ctx.data_mut(|data| data.insert_temp(installed_id(), Installed(tools)));
}

/// The app's tools changed: the host is told.
#[cfg(not(target_arch = "wasm32"))]
pub fn tools_changed(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(changed_id(), Changed(true)));
}

/// The runner: the tools the app installed.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn installed(ctx: &egui::Context) -> Option<Arc<dyn Tools>> {
    ctx.data_mut(|data| {
        let installed = data.get_temp::<Installed>(installed_id());
        data.remove::<Installed>(installed_id());
        installed
    })
    .map(|Installed(tools)| tools)
}

/// The runner: whether the app's tools changed since the last call.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn take_changed(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<Changed>(changed_id())).is_some_and(|Changed(changed)| changed)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    /// Echoes its arguments, or waits until it is cancelled and says so.
    struct Echo;

    impl Tools for Echo {
        fn tools(&self) -> Vec<Value> {
            vec![json!({"name": "echo", "inputSchema": {"type": "object"}})]
        }

        fn call(&self, call: Call, running: &Running) -> Result<Value, Failure> {
            if call.name != "wait" {
                return Ok(call.arguments);
            }
            let (tx, rx) = mpsc::channel();
            running.on_cancel(move || {
                let _ = tx.send(());
            });
            running.progress(1.0, Some(2.0), None);
            rx.recv_timeout(Duration::from_secs(10)).map_err(|_| Failure::refused("test.never", "never cancelled"))?;
            Err(Failure::cancelled())
        }
    }

    fn call(name: &str) -> Call {
        Call { name: name.into(), arguments: json!({"x": 1}), roots: None }
    }

    /// A call answers on its own thread; a cancel reaches a call that waits for it, and its progress
    /// comes first; calls past [`MAX_CALLS`] are refused.
    #[test]
    fn calls_run_on_their_own_thread_and_stop_when_cancelled() {
        let mut served = Served::new(Arc::new(Echo));
        assert_eq!(served.list().tools.len(), 1);
        let (tx, rx) = mpsc::channel();
        let events: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        served.start(1, call("echo"), Arc::clone(&events)).unwrap();
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::Done { req: 1, outcome } => assert_eq!(outcome, Ok(json!({"x": 1}))),
            other => panic!("{other:?}"),
        }
        served.finished(1);
        served.start(2, call("wait"), Arc::clone(&events)).unwrap();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Event::Progress(Progress { req: 2, .. })));
        assert!(served.cancel(2));
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::Done { req: 2, outcome } => assert_eq!(outcome.map_err(|f| f.class), Err(Class::Cancelled)),
            other => panic!("{other:?}"),
        }
        served.finished(2);
        assert!(!served.cancel(2), "an ended call is no longer cancelled");
        for req in 0..MAX_CALLS as u64 {
            served.calls.insert(req, Arc::default());
        }
        assert_eq!(served.start(99, call("echo"), events).map_err(|f| f.code), Err(MCP_BUSY.to_owned()));
    }
}
