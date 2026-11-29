//! The agents the chat can use, as the app lists them. The plain data (kinds, protocols, presets,
//! key rules) is `solidcraft_agent_chat::agents`; here is what reads the app and its preferences.

pub use solidcraft_agent_chat::agents::*;

/// An agent as the picker and the switcher show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// ACP: what to start.
    pub argv: Vec<String>,
    pub version: Option<String>,
    /// `login_found`, `key`, `signed_out`, `unknown` from discovery, `signed_in` after a
    /// successful connection, or empty for an untested custom agent.
    pub login: &'static str,
    /// Found installed (not added by the user).
    pub found: bool,
    pub base_url: String,
    pub model: String,
    pub key: bool,
    pub allow_insecure_http: bool,
    /// API: seconds one model request may take (in range).
    pub request_timeout_s: u64,
    /// API: the reasoning effort to send, empty for none (trimmed, in length).
    pub reasoning_effort: String,
    /// OpenAI-compatible API: use Responses instead of Chat Completions.
    pub openai_responses: bool,
    /// Found installed, but its program didn't start when asked its version: why (#9034).
    pub problem: Option<String>,
    /// Found installed: the command that installs it again.
    pub install: &'static str,
}

impl Entry {
    fn from_config(c: &AgentConfig) -> Entry {
        Entry {
            id: c.id.clone(),
            name: if c.name.trim().is_empty() { c.id.clone() } else { c.name.clone() },
            kind: c.kind,
            argv: super::acp::split_command(&c.command),
            version: None,
            login: "",
            found: false,
            base_url: c.base_url.clone(),
            model: c.model.clone(),
            key: c.key,
            allow_insecure_http: c.kind == Kind::Api && c.allow_insecure_http,
            request_timeout_s: c.request_timeout_s.clamp(MIN_REQUEST_TIMEOUT_S, MAX_REQUEST_TIMEOUT_S),
            reasoning_effort: reasoning_effort(&c.reasoning_effort),
            openai_responses: c.kind == Kind::Api && c.openai_responses && !is_opencode_go(&c.base_url),
            problem: None,
            install: "",
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn service_tiers(&self) -> &'static [ServiceTier] {
        self.kind.protocol().map_or(&[], |protocol| protocol.service_tiers(&self.base_url, self.openai_responses))
    }
    /// A short line under the name: the version, the model, the command, or why it can't start.
    pub fn detail(&self) -> String {
        match self.kind {
            Kind::Api | Kind::Anthropic => format!("{} · {}", self.model, self.base_url),
            Kind::Acp => match (&self.problem, &self.version) {
                (Some(p), _) => solidcraft_ui_text::format("ui.agent_chat_cannot_start", &[("error", p)]),
                (None, Some(v)) => v.clone(),
                (None, None) => super::panel::short_command(&self.argv.join(" ")),
            },
        }
    }
    /// What to tell someone starting an agent that was found but didn't start (#9034): the reason,
    /// and how to install it again. `None` when nothing was seen wrong.
    pub fn problem_hint(&self) -> Option<String> {
        let problem = self.problem.as_deref()?;
        let program = self.argv.first().map(String::as_str).unwrap_or_default();
        Some(solidcraft_ui_text::format(
            "ui.agent_chat_reinstall",
            &[("agent", &self.name), ("program", program), ("error", problem), ("install", self.install)],
        ))
    }
}

/// Every agent the chat can use: the installed ones found, then the ones the user added.
pub fn entries(app: &crate::SolveApp) -> Vec<Entry> {
    let mut out = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(d) = &app.agent_chat.detection {
        out.extend(d.found.iter().map(|f| Entry {
            id: f.id.to_string(),
            name: f.name.to_string(),
            kind: Kind::Acp,
            argv: f.argv.clone(),
            version: f.version.clone(),
            login: f.login.id(),
            found: true,
            base_url: String::new(),
            model: String::new(),
            key: false,
            allow_insecure_http: false,
            request_timeout_s: DEFAULT_REQUEST_TIMEOUT_S,
            reasoning_effort: String::new(),
            openai_responses: false,
            problem: f.problem.clone(),
            install: f.install,
        }));
    }
    out.extend(app.preferences.agents.iter().map(Entry::from_config));
    for entry in &mut out {
        if entry.kind == Kind::Acp
            && let Some(signed_in) = app.agent_chat.login_results.get(&entry.id)
        {
            entry.login = if *signed_in { "signed_in" } else { "signed_out" };
        }
    }
    out
}

/// The agent a conversation uses: the one picked in the panel, else the default, else the first.
pub fn current(app: &crate::SolveApp) -> Option<Entry> {
    let all = entries(app);
    let pick = |id: &str| all.iter().find(|e| e.id == id).cloned();
    app.agent_chat.agent_id.as_deref().and_then(pick).or_else(|| pick(&app.preferences.agent_default)).or_else(|| all.first().cloned())
}

/// The permission mode for an agent: its own, else the global one.
pub fn mode_for(p: &crate::prefs::Prefs, id: &str) -> Mode {
    p.agent_permissions.get(id).copied().unwrap_or(p.ai_permissions)
}

/// The permission mode that holds for an agent: the organization's while its policy sets
/// `ai_permissions` (an agent's own mode doesn't apply then), else [`mode_for`].
pub fn mode_in_force(app: &crate::SolveApp, id: &str) -> Mode {
    if app.policy.locks("ai_permissions") { app.preferences.ai_permissions } else { mode_for(&app.preferences, id) }
}

/// The mode an agent's Permissions row shows: its own choice (None for "Same as above"), or, while
/// the organization's policy sets `ai_permissions`, the mode in force. The agent's own choice is kept,
/// unchanged, for when the policy goes.
pub fn mode_shown(app: &crate::SolveApp, id: &str) -> Option<Mode> {
    if app.policy.locks("ai_permissions") { Some(app.preferences.ai_permissions) } else { app.preferences.agent_permissions.get(id).copied() }
}

/// Whether an "always allow" answer lets `agent` use `tool` without asking. None does while the
/// organization's policy sets `ai_permissions`: the answers are kept for when the policy goes.
pub fn always_allowed_in_force(app: &crate::SolveApp, agent: &str, tool: &str) -> bool {
    !app.policy.locks("ai_permissions") && always_allowed(&app.preferences, agent, tool)
}

/// Whether `tool` is always allowed for `agent`.
pub fn always_allowed(p: &crate::prefs::Prefs, agent: &str, tool: &str) -> bool {
    p.agent_always_allow.get(agent).is_some_and(|t| t.iter().any(|x| x == tool))
}

/// Remember an "always allow" answer.
pub fn remember(p: &mut crate::prefs::Prefs, agent: &str, tool: &str) {
    let list = p.agent_always_allow.entry(agent.to_string()).or_default();
    if !list.iter().any(|x| x == tool) && list.len() < 500 {
        list.push(tool.chars().take(200).collect());
    }
}

/// A free id for a new agent: `prefix-1`, `prefix-2`, …
pub fn new_id(p: &crate::prefs::Prefs, prefix: &str) -> String {
    (1..).map(|n| format!("{prefix}-{n}")).find(|id| !p.agents.iter().any(|a| &a.id == id)).unwrap_or_else(|| prefix.to_string())
}

/// An endpoint people commonly add, with the base URL to start from.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_key_consent_defaults_off_and_only_relaxes_http_for_that_entry() {
        let old: AgentConfig = serde_json::from_value(serde_json::json!({
            "id":"private", "kind":"api", "base_url":"http://192.168.1.100:8000/v1", "key":true
        }))
        .unwrap();
        assert!(!old.allow_insecure_http);
        assert!(!key_allowed_for(&old.base_url, Entry::from_config(&old).allow_insecure_http));
        let opted_in = AgentConfig { allow_insecure_http: true, ..old.clone() };
        let loaded: AgentConfig = serde_json::from_str(&serde_json::to_string(&opted_in).unwrap()).unwrap();
        assert!(key_allowed_for(&loaded.base_url, Entry::from_config(&loaded).allow_insecure_http));
        assert!(!key_allowed_for(&old.base_url, Entry::from_config(&old).allow_insecure_http));
        assert!(!key_allowed_for("ftp://192.168.1.100", true));
        let anthropic = AgentConfig { kind: Kind::Anthropic, ..opted_in };
        assert!(!key_allowed_for(&anthropic.base_url, Entry::from_config(&anthropic).allow_insecure_http));
    }

    #[test]
    fn modes_and_ids_round_trip() {
        for m in Mode::ALL {
            assert_eq!(Mode::parse(m.id()), Some(m));
        }
        let mut p = crate::prefs::Prefs::default();
        assert_eq!(p.ai_permissions, Mode::Edits, "model edits run, files ask: the default");
        p.agent_permissions.insert("codex".into(), Mode::Ask);
        assert_eq!(mode_for(&p, "codex"), Mode::Ask);
        assert_eq!(mode_for(&p, "claude"), Mode::Edits);
        remember(&mut p, "claude", "mcp__solidcraft__save");
        remember(&mut p, "claude", "mcp__solidcraft__save");
        assert!(always_allowed(&p, "claude", "mcp__solidcraft__save") && !always_allowed(&p, "codex", "mcp__solidcraft__save"));
        assert_eq!(p.agent_always_allow["claude"].len(), 1);
        p.agents.push(AgentConfig { id: "api-1".into(), ..Default::default() });
        assert_eq!(new_id(&p, "api"), "api-2");
        assert_eq!(normalize_url(" http://localhost:11434/v1/ ").as_deref(), Ok("http://localhost:11434/v1"));
        assert!(normalize_url("localhost:11434").is_err());
    }

    #[test]
    fn request_timeouts_default_to_300_s_and_stay_between_30_s_and_an_hour() {
        assert_eq!(AgentConfig::default().request_timeout_s, 300);
        assert_eq!(request_timeout_s(600.4), 600);
        assert_eq!(request_timeout_s(1.0), 30);
        assert_eq!(request_timeout_s(-5.0), 30);
        assert_eq!(request_timeout_s(1e300), 3600);
        assert_eq!(request_timeout_s(f64::NAN), 300);
        assert_eq!(request_timeout_s(f64::INFINITY), 300);
        // An older preferences file has no timeout: the default; a hand-edited one is clamped where used.
        let old: AgentConfig = serde_json::from_str(r#"{"id":"api-1","kind":"api","base_url":"http://localhost:11434/v1","model":"m"}"#).unwrap();
        assert_eq!(old.request_timeout_s, 300);
        let wild: AgentConfig = serde_json::from_str(r#"{"id":"api-2","kind":"api","request_timeout_s":99999}"#).unwrap();
        assert_eq!(Entry::from_config(&wild).request_timeout_s, 3600);
        let saved = AgentConfig { id: "api-3".into(), kind: Kind::Api, request_timeout_s: 1200, ..Default::default() };
        let back: AgentConfig = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
        assert_eq!(back, saved);
    }

    #[test]
    fn reasoning_effort_defaults_to_empty_and_is_trimmed_and_capped() {
        assert!(AgentConfig::default().reasoning_effort.is_empty());
        // An older preferences file has no effort: empty, so nothing is sent.
        let old: AgentConfig = serde_json::from_str(r#"{"id":"api-1","kind":"api","base_url":"http://localhost:11434/v1","model":"m"}"#).unwrap();
        assert!(old.reasoning_effort.is_empty());
        assert_eq!(reasoning_effort("  high "), "high");
        assert!(reasoning_effort("   ").is_empty());
        let long = reasoning_effort(&"x".repeat(500));
        assert_eq!(long.chars().count(), MAX_REASONING_EFFORT_LEN);
        let saved = AgentConfig { id: "api-2".into(), kind: Kind::Api, reasoning_effort: "max".into(), ..Default::default() };
        let back: AgentConfig = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
        assert_eq!(back, saved);
        // The entry carries it trimmed; a hand-edited over-long one is capped where used.
        assert_eq!(Entry::from_config(&saved).reasoning_effort, "max");
        let wild: AgentConfig = serde_json::from_str(&format!(r#"{{"id":"api-3","kind":"api","reasoning_effort":"{}"}}"#, "y".repeat(500))).unwrap();
        assert_eq!(Entry::from_config(&wild).reasoning_effort.chars().count(), MAX_REASONING_EFFORT_LEN);
    }
}
