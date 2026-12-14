//! The agent tools of the apps docked in this window (docs/docking-protocol.md, Agents). The
//! docking layer registers one [`ToolProvider`] per docked app; the control channel lists their
//! tools (`mcp.docked.tools`) and runs them (`mcp.docked.call`) for SolidCraft's MCP server, which
//! offers them to its agents beside its own. Nothing here knows how a provider reaches its app.

use serde_json::{Value, json};

/// How a docked tool call ends: the MCP `CallToolResult`, or why it could not run. Called once,
/// from any thread.
pub type Answer = Box<dyn FnOnce(Result<Value, String>) + Send>;

/// One docked app's MCP tools, as its own MCP server serves them.
pub trait ToolProvider {
    /// The app's id from its docking session (`fieldcraft`).
    fn id(&self) -> &str;
    /// The app's name (`FieldCraft`).
    fn name(&self) -> &str;
    /// Its tools now: MCP `Tool`s, named as its own MCP server names them.
    fn tools(&self) -> Vec<Value>;
    /// Start tool `name` with `arguments` and return at once; `answer` gets the result. The app
    /// checks the call itself. A call is neither cancelled nor reports progress here yet: the
    /// control channel has no way to carry either for a request the app does not run itself.
    fn call(&mut self, name: &str, arguments: Value, answer: Answer);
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

    /// `mcp.docked.call`: start tool `name` of app `app`; `Err` when no such app is docked.
    pub(crate) fn call(&mut self, app: &str, name: &str, arguments: Value, answer: Answer) -> Result<(), String> {
        let provider = self.providers.iter_mut().find(|p| p.id() == app).ok_or_else(|| format!("no app `{app}` is docked in SolidCraft"))?;
        provider.call(name, arguments, answer);
        Ok(())
    }
}
