//! The iPad's MCP server runs on the API worker, without a child process or a listening port.
//! Every control request still goes through the conversation's existing approval/undo gate.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use solidcraft_control::ControlRequest;
use solidcraft_engine::io::vfs;
use solidcraft_ui_egui::agent_chat::backend::{McpStartContext, McpTransport};

struct Window {
    requests: Sender<ControlRequest>,
    wake: Arc<dyn Fn() + Send + Sync>,
    cancel: Arc<AtomicBool>,
    timeout: Duration,
}

impl solidcraft_mcp::Backend for Window {
    fn call(&mut self, method: &str, mut params: Value) -> Result<Value, String> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err("cancelled by the user".into());
        }
        if let (Some(scope), Some(fields)) = (vfs::current_scope(), params.as_object_mut()) {
            fields.insert("allow_paths".into(), json!(scope.roots()));
            fields.insert("design_folders".into(), json!(scope.design_roots()));
        }
        let (mut request, answer) = ControlRequest::new(method, params);
        request.app_only = true;
        let ticket = request.ticket.clone();
        self.requests.send(request).map_err(|_| "the document window closed".to_owned())?;
        (self.wake)();
        let deadline = Instant::now() + self.timeout;
        loop {
            if self.cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
                ticket.cancel();
                return Err("the tool call was cancelled or timed out".into());
            }
            match answer.recv_timeout(Duration::from_millis(40)) {
                Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                    return Ok(reply.get("result").cloned().unwrap_or(Value::Null));
                }
                Ok(reply) => return Err(reply.get("error").and_then(Value::as_str).unwrap_or("the tool failed").to_owned()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("the document window closed".into()),
            }
        }
    }

    fn has_ui(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "SolidCraft iPad document".into()
    }
    fn supports_plugin_tools(&mut self) -> bool {
        true
    }
}

pub fn transport(context: McpStartContext) -> McpTransport {
    // Like the desktop bridge, the open design's safe folder joins this restricted scope.
    let scope = solidcraft_mcp::agent_scope(std::iter::once(context.cwd));
    let window = Window { requests: context.requests, wake: context.wake, cancel: context.cancel, timeout: context.timeout };
    let mut server = solidcraft_mcp::Server::new(Box::new(window)).with_path_scope(Some(scope));
    Box::new(move |message| server.handle(message))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solidcraft_mcp::Backend as _;

    #[test]
    fn embedded_tools_forward_scope_and_errors_through_the_window_gate() {
        let root = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let scope = vfs::PathScope::new([root.clone()]);
        let (send, receive) = std::sync::mpsc::channel::<ControlRequest>();
        let join = std::thread::spawn(move || {
            let request = receive.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(request.app_only);
            assert_eq!(request.method, "engine.execute");
            assert_eq!(request.params["command"], "solid.box");
            assert!(request.params["allow_paths"].as_array().unwrap().iter().any(|p| p == &json!(root)));
            request.reply.send(json!({"ok":false,"error":"approval denied"})).unwrap();
        });
        let mut window = Window { requests: send, wake: Arc::new(|| {}), cancel: Arc::new(AtomicBool::new(false)), timeout: Duration::from_secs(5) };
        let answer = vfs::scoped(Some(scope), || window.call("engine.execute", json!({"command":"solid.box","params":{}})));
        assert_eq!(answer.unwrap_err(), "approval denied");
        join.join().unwrap();
    }

    #[test]
    fn embedded_cancel_never_sends_another_command() {
        let (send, receive) = std::sync::mpsc::channel();
        let mut window = Window { requests: send, wake: Arc::new(|| {}), cancel: Arc::new(AtomicBool::new(true)), timeout: Duration::from_secs(5) };
        assert!(window.call("engine.execute", json!({"command":"doc.new"})).is_err());
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn embedded_cancel_removes_a_queued_command_before_the_window_can_apply_it() {
        let (send, receive) = std::sync::mpsc::channel::<ControlRequest>();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let join = std::thread::spawn(move || {
            let mut window = Window { requests: send, wake: Arc::new(|| {}), cancel: stop, timeout: Duration::from_secs(5) };
            window.call("engine.execute", json!({"command":"solid.box","params":{}}))
        });
        let request = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(request.app_only);
        assert!(!request.ticket.is_cancelled());
        cancel.store(true, Ordering::Relaxed);
        assert!(join.join().unwrap().is_err());
        // The same admission check the window uses refuses this late, otherwise valid command.
        assert!(!request.ticket.take());
        assert!(request.ticket.is_cancelled());
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn embedded_server_speaks_the_existing_mcp_lifecycle_without_a_process() {
        let (send, _receive) = std::sync::mpsc::channel();
        let mut server = transport(McpStartContext {
            requests: send,
            cwd: std::env::temp_dir(),
            wake: Arc::new(|| {}),
            cancel: Arc::new(AtomicBool::new(false)),
            timeout: Duration::from_secs(5),
        });
        let response = server(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"ipad-test","version":"1"}
        }}))
        .unwrap();
        assert_eq!(response["result"]["serverInfo"]["name"], "solidcraft");
        assert!(server(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
    }
}
