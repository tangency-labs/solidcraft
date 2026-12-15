//! The agent tools of the apps docked in this window (docs/docking-protocol.md, Agents). The
//! docking layer registers one [`ToolProvider`] per docked app; the control channel lists their
//! tools (`mcp.docked.tools`) and runs them (`mcp.docked.call`) for SolidCraft's MCP server, which
//! offers them to its agents beside its own. Nothing here knows how a provider reaches its app.

use serde_json::{Value, json};

/// One call to a docked app's tool: a delegated control request
/// ([`solidcraft_control::Delegations`]), which the provider reports progress on and answers, once,
/// with [`solidcraft_control::docked::Ended`].
pub struct ToolCall {
    /// The delegated request's key.
    pub key: u64,
    /// The tool's name in the app.
    pub name: String,
    pub arguments: Value,
    /// The folders the agent's files are kept to; `None`: anywhere.
    pub roots: Option<Vec<String>>,
    /// How long the caller waits for the answer: past it the call fails as timed out.
    pub timeout: std::time::Duration,
}

/// One docked app's MCP tools, as its own MCP server serves them.
pub trait ToolProvider {
    /// The app's id from its docking session (`fieldcraft`).
    fn id(&self) -> &str;
    /// The app's name (`FieldCraft`).
    fn name(&self) -> &str;
    /// Its tools now: MCP `Tool`s, named as its own MCP server names them.
    fn tools(&self) -> Vec<Value>;
    /// Start `call` and return at once. The app checks the call itself.
    fn call(&mut self, call: ToolCall);
}

/// The providers of the apps docked now, and whether their tools changed since the subscribed
/// connections were told.
#[derive(Default)]
pub struct Registry {
    providers: Vec<Box<dyn ToolProvider>>,
    changed: bool,
}

impl Registry {
    /// Add `provider`, in place of one with the same app id.
    pub fn register(&mut self, provider: Box<dyn ToolProvider>) {
        self.providers.retain(|p| p.id() != provider.id());
        self.providers.push(provider);
        self.changed = true;
    }

    /// Drop the provider of app `id` (its session ended).
    pub fn unregister(&mut self, id: &str) {
        let before = self.providers.len();
        self.providers.retain(|p| p.id() != id);
        self.changed |= self.providers.len() != before;
    }

    /// A provider's tools changed (the app's `mcp.tools_changed`).
    pub fn tools_changed(&mut self) {
        self.changed = true;
    }

    /// Whether the tools changed since this was last asked.
    pub(crate) fn take_change(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// `mcp.docked.tools`: every docked app with its tools, `{apps: [{id, name, tools}]}`.
    pub(crate) fn listing(&self) -> Value {
        let apps: Vec<Value> = self.providers.iter().map(|p| json!({"id": p.id(), "name": p.name(), "tools": p.tools()})).collect();
        json!({"apps": apps})
    }

    /// `mcp.docked.call`: start `call` on app `app`; `Err` when no such app is docked.
    pub(crate) fn call(&mut self, app: &str, call: ToolCall) -> Result<(), String> {
        let provider = self.providers.iter_mut().find(|p| p.id() == app).ok_or_else(|| format!("no app `{app}` is docked in SolidCraft"))?;
        provider.call(call);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use solidcraft_control::docked::Ended;
    use solidcraft_control::{Cancel, Progress};

    use super::{ToolCall, ToolProvider};
    use crate::control::{ControlRequest, Outcome, handle};

    /// A docked app whose calls wait until the test ends them.
    struct Waiting {
        calls: Arc<Mutex<Vec<ToolCall>>>,
    }

    impl ToolProvider for Waiting {
        fn id(&self) -> &str {
            "fieldcraft"
        }
        fn name(&self) -> &str {
            "FieldCraft"
        }
        fn tools(&self) -> Vec<Value> {
            vec![json!({"name": "execute", "inputSchema": {"type": "object"}})]
        }
        fn call(&mut self, call: ToolCall) {
            self.calls.lock().unwrap().push(call);
        }
    }

    /// A registered app's tools are listed; a call is a delegated request, with the agent's folders
    /// as its roots and the control channel's ceiling as its deadline, its progress shown and a
    /// cancel asking it to stop, answered once when the app answers; an app that left is refused.
    #[test]
    fn a_docked_call_is_delegated_and_answered_when_the_app_does() {
        let mut h = crate::scenario::Harness::new();
        let calls = Arc::new(Mutex::new(Vec::new()));
        h.app.docked_tools.register(Box::new(Waiting { calls: Arc::clone(&calls) }));
        let listed = h.call("mcp.docked.tools", json!({}));
        assert_eq!(listed["result"]["apps"][0]["id"], "fieldcraft", "{listed}");
        assert_eq!(listed["result"]["apps"][0]["tools"][0]["name"], "execute", "{listed}");

        let params = json!({"app": "fieldcraft", "name": "execute", "arguments": {"command": "solve.run"}, "allow_paths": [std::env::temp_dir()]});
        let (req, rx) = ControlRequest::new("mcp.docked.call", params);
        assert!(matches!(handle(&mut h.app, &h.ctx, &req), Outcome::Deferred));
        assert!(rx.try_recv().is_err(), "no answer before the app's");
        let call = calls.lock().unwrap().pop().unwrap();
        assert_eq!((call.name.as_str(), &call.arguments), ("execute", &json!({"command": "solve.run"})));
        assert!(call.roots.as_ref().is_some_and(|roots| !roots.is_empty()), "{:?}", call.roots);
        assert_eq!(call.timeout, solidcraft_control::LONG_WAIT, "no timeout_ms: the control channel's ceiling");
        assert!(h.app.delegated.report(call.key, Progress { done: 120.0, total: Some(400.0), message: Some("Iteration 120".into()) }));
        assert_eq!(req.ticket.progress().map(|p| (p.done, p.total)), Some((120.0, Some(400.0))));
        assert_eq!(req.ticket.cancel(), Cancel::Asked);
        assert!(h.app.delegated.take_stop(call.key));
        assert!(h.app.delegated.answer(call.key, json!({"ok": true, "result": Ended::Cancelled("stopped at iteration 120".into())})));
        assert_eq!(rx.try_recv().unwrap(), json!({"ok": true, "result": {"cancelled": "stopped at iteration 120"}}));

        h.app.docked_tools.unregister("fieldcraft");
        assert!(h.app.docked_tools.take_change());
        let (req, rx) = ControlRequest::new("mcp.docked.call", json!({"app": "fieldcraft", "name": "execute"}));
        assert!(matches!(handle(&mut h.app, &h.ctx, &req), Outcome::Deferred));
        let gone = rx.try_recv().unwrap();
        assert!(gone["error"].as_str().is_some_and(|e| e.contains("no app `fieldcraft`")), "{gone}");
    }
}
