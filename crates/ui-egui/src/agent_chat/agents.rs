//! The agents the chat can use: the installed ones it finds by itself (Claude Code, Codex,
//! Antigravity, OpenCode, …) and the ones the user adds (another ACP command, or an API endpoint
//! such as Ollama, LM Studio, OpenAI, Anthropic or OpenCode Go). Also the permission modes.
//! Preferences only: no design data, no keys (those are in the system keychain).

use serde::{Deserialize, Serialize};

/// How much the agent may do without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Every change to the design, file and destructive action asks first.
    Ask,
    /// Modelling commands run; files and destructive actions still ask (the default).
    #[default]
    Edits,
    /// Nothing asks (crash reports and the folder limits still hold).
    All,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Ask, Mode::Edits, Mode::All];
    pub fn id(self) -> &'static str {
        match self {
            Mode::Ask => "ask",
            Mode::Edits => "edits",
            Mode::All => "all",
        }
    }
    pub fn parse(s: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.id() == s)
    }
    pub fn label(self) -> &'static str {
        solidcraft_ui_text::tr(match self {
            Mode::Ask => msg!("ui.ai_mode_ask"),
            Mode::Edits => msg!("ui.ai_mode_edits"),
            Mode::All => msg!("ui.ai_mode_all"),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A program that speaks the Agent Client Protocol.
    #[default]
    Acp,
    /// An OpenAI-compatible chat completions endpoint.
    Api,
    /// An Anthropic-compatible Messages endpoint.
    Anthropic,
}

impl Kind {
    /// The id written in preferences and on the control channel.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Acp => "acp",
            Kind::Api => "api",
            Kind::Anthropic => "anthropic",
        }
    }
    /// Whether the agent is an endpoint SolidCraft talks to itself (either protocol).
    pub fn is_api(self) -> bool {
        matches!(self, Kind::Api | Kind::Anthropic)
    }
    /// The wire protocol of an added endpoint; `None` for an ACP agent.
    pub fn protocol(self) -> Option<Protocol> {
        match self {
            Kind::Acp => None,
            Kind::Api => Some(Protocol::OpenAi),
            Kind::Anthropic => Some(Protocol::Anthropic),
        }
    }
}

/// The wire protocol of an endpoint the user added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Protocol {
    /// `{base}/chat/completions`, as Ollama, LM Studio, OpenAI and their kin speak.
    #[default]
    OpenAi,
    /// `{base}/v1/messages`, as the Anthropic Messages API and compatible endpoints speak.
    Anthropic,
}

impl Protocol {
    pub fn kind(self) -> Kind {
        match self {
            Protocol::OpenAi => Kind::Api,
            Protocol::Anthropic => Kind::Anthropic,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn service_tiers(self, base_url: &str, responses: bool) -> &'static [ServiceTier] {
        match self {
            Protocol::OpenAi if responses && !is_opencode_go(base_url) => &[ServiceTier::Default, ServiceTier::Fast, ServiceTier::Ultrafast],
            Protocol::OpenAi if base_url.trim().trim_end_matches('/').eq_ignore_ascii_case(OPENAI_API_BASE) => {
                &[ServiceTier::Default, ServiceTier::Fast]
            }
            _ => &[],
        }
    }
}

/// The API protocol an endpoint uses, as the Add agent dialog offers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ApiProtocol {
    /// `{base}/chat/completions`, as Ollama, LM Studio, OpenAI and their kin speak.
    #[default]
    OpenAiChat,
    /// `{base}/responses`, for endpoints that support OpenAI's Responses API.
    OpenAiResponses,
    /// `{base}/v1/messages`, as the Anthropic Messages API and compatible endpoints speak.
    AnthropicMessages,
    /// OpenCode Go chooses Chat Completions, Responses, Anthropic Messages or Gemini per model.
    OpenCodeGoAuto,
}

impl ApiProtocol {
    pub const ALL: [ApiProtocol; 4] =
        [ApiProtocol::OpenAiChat, ApiProtocol::OpenAiResponses, ApiProtocol::AnthropicMessages, ApiProtocol::OpenCodeGoAuto];

    /// The id used in UI handles and tests.
    pub fn id(self) -> &'static str {
        match self {
            ApiProtocol::OpenAiChat => "openai_chat",
            ApiProtocol::OpenAiResponses => "openai_responses",
            ApiProtocol::AnthropicMessages => "anthropic_messages",
            ApiProtocol::OpenCodeGoAuto => "opencode_go_auto",
        }
    }

    pub fn label(self) -> &'static str {
        solidcraft_ui_text::tr(match self {
            ApiProtocol::OpenAiChat => msg!("ui.ai_protocol_openai_chat"),
            ApiProtocol::OpenAiResponses => msg!("ui.ai_protocol_openai_responses"),
            ApiProtocol::AnthropicMessages => msg!("ui.ai_protocol_anthropic_messages"),
            ApiProtocol::OpenCodeGoAuto => msg!("ui.ai_protocol_opencode_go_auto"),
        })
    }

    /// The wire protocol the API backend talks.
    pub fn wire(self) -> Protocol {
        match self {
            ApiProtocol::AnthropicMessages => Protocol::Anthropic,
            ApiProtocol::OpenAiChat | ApiProtocol::OpenAiResponses | ApiProtocol::OpenCodeGoAuto => Protocol::OpenAi,
        }
    }

    pub fn kind(self) -> Kind {
        self.wire().kind()
    }

    /// Whether the stored `openai_responses` flag is set for this protocol.
    pub fn openai_responses(self) -> bool {
        self == ApiProtocol::OpenAiResponses
    }
}

const OPENAI_API_BASE: &str = "https://api.openai.com/v1";

/// The service tier requested for an endpoint turn. Default lets the provider choose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceTier {
    #[default]
    Default,
    Fast,
    Ultrafast,
}

impl ServiceTier {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Fast => "fast",
            Self::Ultrafast => "ultrafast",
        }
    }

    pub(super) fn label(self) -> &'static str {
        solidcraft_ui_text::tr(match self {
            Self::Default => msg!("ui.agent_chat_service_tier_default"),
            Self::Fast => msg!("ui.agent_chat_service_tier_fast"),
            Self::Ultrafast => msg!("ui.agent_chat_service_tier_ultrafast"),
        })
    }
}

/// Whether `base_url` is an OpenCode Go endpoint: model requests to all of them
/// carry `x-opencode-session` (the `zen/go` gateway and the per-model
/// `inference/go/...` endpoints alike). The model list and connection test are
/// plain GETs and send none.
pub(super) fn is_opencode_go(base_url: &str) -> bool {
    let u = base_url.trim().to_ascii_lowercase();
    u.starts_with("https://opencode.ai/") && u.contains("/go")
}

/// The API protocol a stored endpoint uses. Existing `kind` and `openai_responses` values map
/// without being rewritten: `api` is Chat or Responses, `anthropic` is Messages, and OpenCode Go
/// keeps its automatic per-model routing.
pub(super) fn api_protocol_of(kind: Kind, base_url: &str, openai_responses: bool) -> Option<ApiProtocol> {
    match kind {
        Kind::Acp => None,
        Kind::Anthropic => Some(ApiProtocol::AnthropicMessages),
        Kind::Api if is_opencode_go(base_url) => Some(ApiProtocol::OpenCodeGoAuto),
        Kind::Api if openai_responses => Some(ApiProtocol::OpenAiResponses),
        Kind::Api => Some(ApiProtocol::OpenAiChat),
    }
}

/// A model discovered for a harness/agent and persisted across restarts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CachedAgentModel {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// An agent the user added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// ACP: the command line.
    pub command: String,
    /// API: the endpoint (`…/v1`) and model.
    pub base_url: String,
    pub model: String,
    /// Added with the Ollama preset (even if its display name changes).
    pub ollama: bool,
    /// API: a key is stored for it in the system keychain.
    pub key: bool,
    /// OpenAI-compatible API: explicit consent to send the key over HTTP to this endpoint.
    pub allow_insecure_http: bool,
    /// API: how long one model request may take, in seconds (clamped to
    /// [`MIN_REQUEST_TIMEOUT_S`]..=[`MAX_REQUEST_TIMEOUT_S`] where it is used).
    pub request_timeout_s: u64,
    /// API: the reasoning effort to send as `reasoning_effort`; empty sends nothing and the
    /// provider's own default applies (trimmed and length-capped by [`reasoning_effort`]).
    pub reasoning_effort: String,
    /// OpenAI-compatible API: use Responses instead of Chat Completions.
    pub openai_responses: bool,
}

impl AgentConfig {
    /// The API protocol this endpoint uses; `None` for an ACP agent.
    pub fn api_protocol(&self) -> Option<ApiProtocol> {
        api_protocol_of(self.kind, &self.base_url, self.openai_responses)
    }
}

impl Default for AgentConfig {
    fn default() -> AgentConfig {
        AgentConfig {
            id: String::new(),
            name: String::new(),
            kind: Kind::default(),
            command: String::new(),
            base_url: String::new(),
            model: String::new(),
            ollama: false,
            key: false,
            allow_insecure_http: false,
            request_timeout_s: DEFAULT_REQUEST_TIMEOUT_S,
            reasoning_effort: String::new(),
            openai_responses: false,
        }
    }
}

/// How long one model request to an endpoint may take by default, in seconds.
pub const DEFAULT_REQUEST_TIMEOUT_S: u64 = 300;
/// The shortest request timeout an endpoint can have.
pub const MIN_REQUEST_TIMEOUT_S: u64 = 30;
/// The longest request timeout an endpoint can have (an hour).
pub const MAX_REQUEST_TIMEOUT_S: u64 = 3600;

/// A request timeout in range: seconds from a preferences file, the dialog or the control
/// channel, rounded and clamped; anything not a finite number is the default.
pub fn request_timeout_s(secs: f64) -> u64 {
    if !secs.is_finite() {
        return DEFAULT_REQUEST_TIMEOUT_S;
    }
    // Clamped first, so the cast is exact.
    secs.round().clamp(MIN_REQUEST_TIMEOUT_S as f64, MAX_REQUEST_TIMEOUT_S as f64) as u64
}

/// The longest reasoning effort an endpoint can be given (no provider names one near this).
pub const MAX_REASONING_EFFORT_LEN: usize = 64;

/// A reasoning effort as stored: trimmed, and capped so a hand-edited preferences file or the
/// control channel cannot carry an absurd value into every request. Empty means "send nothing".
pub fn reasoning_effort(raw: &str) -> String {
    raw.trim().chars().take(MAX_REASONING_EFFORT_LEN).collect()
}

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
    /// The API protocol this endpoint uses; `None` for an ACP agent.
    pub fn api_protocol(&self) -> Option<ApiProtocol> {
        api_protocol_of(self.kind, &self.base_url, self.openai_responses)
    }
    /// A short line under the name: the version, the model, the command, or why it can't start.
    pub fn detail(&self) -> String {
        match self.kind {
            Kind::Api | Kind::Anthropic => format!("{} · {}", self.model, self.base_url),
            Kind::Acp => match (&self.problem, &self.version) {
                (Some(p), _) => tr!("ui.agent_chat_cannot_start", error = p),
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
        Some(tr!("ui.agent_chat_reinstall", agent = &self.name, program = program, error = problem, install = self.install))
    }
}

/// Every agent the chat can use: the installed ones found, then the ones the user added.
pub fn entries(app: &crate::SolveApp) -> Vec<Entry> {
    entries_with(
        #[cfg(not(target_arch = "wasm32"))]
        app.agent_chat.detection.as_ref(),
        &app.agent_chat.login_results,
        &app.preferences,
    )
}

pub(super) fn entries_with(
    #[cfg(not(target_arch = "wasm32"))] detection: Option<&super::discover::Detection>,
    login_results: &std::collections::HashMap<String, bool>,
    preferences: &crate::prefs::Prefs,
) -> Vec<Entry> {
    let mut out = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(d) = detection {
        out.extend(d.found.iter().filter(|f| !preferences.agent_hidden_discovered.contains(f.id)).map(|f| Entry {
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
    out.extend(preferences.agents.iter().map(Entry::from_config));
    for entry in &mut out {
        if entry.kind == Kind::Acp
            && let Some(signed_in) = login_results.get(&entry.id)
        {
            entry.login = if *signed_in { "signed_in" } else { "signed_out" };
        }
    }
    out
}

/// The agent a conversation uses: the one picked in the panel, else the default, else the first.
pub fn current(app: &crate::SolveApp) -> Option<Entry> {
    let all = entries(app);
    pick_entry(&all, app.agent_chat.agent_id.as_deref(), &app.preferences.agent_default)
}

pub(super) fn pick_entry(all: &[Entry], agent_id: Option<&str>, default_id: &str) -> Option<Entry> {
    let pick = |id: &str| all.iter().find(|e| e.id == id).cloned();
    agent_id.and_then(pick).or_else(|| pick(default_id)).or_else(|| all.first().cloned())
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

/// One API protocol a provider supports, with the base URL it starts from.
#[derive(Clone, Copy, Debug)]
pub struct ProviderProtocol {
    pub protocol: ApiProtocol,
    pub base_url: &'static str,
}

/// A provider people can add an API endpoint for. A provider declares every API protocol it
/// offers, in the order the dialog defaults through them.
#[derive(Clone, Copy, Debug)]
pub struct ApiProvider {
    pub name: &'static str,
    pub protocols: &'static [ProviderProtocol],
}

impl ApiProvider {
    pub fn protocol(&self, protocol: ApiProtocol) -> Option<&'static ProviderProtocol> {
        self.protocols.iter().find(|p| p.protocol == protocol)
    }

    pub fn default_protocol(&self) -> ApiProtocol {
        self.protocols.first().map(|p| p.protocol).unwrap_or_default()
    }
}

const fn on(protocol: ApiProtocol, base_url: &'static str) -> ProviderProtocol {
    ProviderProtocol { protocol, base_url }
}

/// Every API provider, in one list. Ollama is first (the default in the Add agent dialog);
/// OpenRouter is last.
pub const PROVIDERS: &[ApiProvider] = &[
    ApiProvider {
        name: "Ollama",
        protocols: &[on(ApiProtocol::OpenAiChat, "http://localhost:11434/v1"), on(ApiProtocol::OpenAiResponses, "http://localhost:11434/v1")],
    },
    ApiProvider {
        name: "LM Studio",
        protocols: &[on(ApiProtocol::OpenAiChat, "http://localhost:1234/v1"), on(ApiProtocol::OpenAiResponses, "http://localhost:1234/v1")],
    },
    ApiProvider { name: "Rapid-MLX", protocols: &[on(ApiProtocol::OpenAiChat, "http://localhost:8000/v1")] },
    ApiProvider { name: "OpenClaw", protocols: &[on(ApiProtocol::OpenAiChat, "http://localhost:18789/v1")] },
    ApiProvider { name: "OpenAI", protocols: &[on(ApiProtocol::OpenAiChat, OPENAI_API_BASE), on(ApiProtocol::OpenAiResponses, OPENAI_API_BASE)] },
    ApiProvider { name: "Anthropic", protocols: &[on(ApiProtocol::AnthropicMessages, "https://api.anthropic.com/v1")] },
    ApiProvider {
        name: "Mistral AI",
        protocols: &[on(ApiProtocol::OpenAiChat, "https://api.mistral.ai/v1"), on(ApiProtocol::OpenAiResponses, "https://api.mistral.ai/v1")],
    },
    ApiProvider { name: "Google Gemini", protocols: &[on(ApiProtocol::OpenAiChat, "https://generativelanguage.googleapis.com/v1beta/openai")] },
    ApiProvider { name: "Mammouth AI", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.mammouth.ai/v1")] },
    ApiProvider { name: "OpenCode Go", protocols: &[on(ApiProtocol::OpenCodeGoAuto, "https://opencode.ai/zen/go/v1")] },
    ApiProvider {
        name: "DeepSeek",
        protocols: &[
            on(ApiProtocol::OpenAiChat, "https://api.deepseek.com"),
            on(ApiProtocol::AnthropicMessages, "https://api.deepseek.com/anthropic"),
        ],
    },
    ApiProvider {
        name: "Qwen",
        protocols: &[
            on(ApiProtocol::OpenAiChat, "https://dashscope-intl.aliyuncs.com/compatible-mode/v1"),
            on(ApiProtocol::AnthropicMessages, "https://dashscope-intl.aliyuncs.com/apps/anthropic"),
        ],
    },
    ApiProvider { name: "Cheaper Inference", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.cheaperinference.com/v1")] },
    // UnoRouter serves OpenAI-compatible chat completions and GET /v1/models (#17068).
    ApiProvider { name: "UnoRouter", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.unorouter.com/v1")] },
    ApiProvider { name: "LLMTR", protocols: &[on(ApiProtocol::OpenAiChat, "https://llmtr.com/v1")] },
    ApiProvider { name: "Morse", protocols: &[on(ApiProtocol::OpenAiChat, "https://inference.trymorse.ai/v1")] },
    ApiProvider { name: "Atlas Cloud", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.atlascloud.ai/v1")] },
    ApiProvider { name: "Atlara", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.atlara.ai/v1")] },
    ApiProvider { name: "bf16.ai", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.bf16.ai/v1")] },
    ApiProvider { name: "Hopscotch", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.hopscotchlabs.ai/v1")] },
    // AI/ML API lists image, video and speech models too; the picker keeps the chat ones (#20006).
    ApiProvider { name: "AI/ML API", protocols: &[on(ApiProtocol::OpenAiChat, "https://api.aimlapi.com/v1")] },
    ApiProvider {
        name: "OpenRouter",
        protocols: &[on(ApiProtocol::OpenAiChat, "https://openrouter.ai/api/v1"), on(ApiProtocol::OpenAiResponses, "https://openrouter.ai/api/v1")],
    },
];

/// The protocols a Custom URL can choose: OpenCode Go's automatic routing is tied to OpenCode Go.
pub const CUSTOM_PROTOCOLS: &[ProviderProtocol] =
    &[on(ApiProtocol::OpenAiChat, ""), on(ApiProtocol::OpenAiResponses, ""), on(ApiProtocol::AnthropicMessages, "")];

/// The provider index that stands for a Custom URL.
pub const CUSTOM_PROVIDER: usize = PROVIDERS.len();

/// The protocol choices for `provider`: its own, or [`CUSTOM_PROTOCOLS`] for a Custom URL.
pub fn provider_protocols(provider: usize) -> &'static [ProviderProtocol] {
    PROVIDERS.get(provider).map_or(CUSTOM_PROTOCOLS, |p| p.protocols)
}

/// The preset base URL for `provider` and `protocol`; `None` for a Custom URL or a protocol the
/// provider does not offer.
pub fn provider_base_url(provider: usize, protocol: ApiProtocol) -> Option<&'static str> {
    PROVIDERS.get(provider)?.protocol(protocol).map(|p| p.base_url)
}

pub fn provider_index(name: &str) -> Option<usize> {
    PROVIDERS.iter().position(|p| p.name == name)
}

/// Whether a key may be sent to `url`: only over HTTPS, or to this computer.
pub fn key_safe_for(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    if u.starts_with("https://") {
        return true;
    }
    let Some(rest) = u.strip_prefix("http://") else { return false };
    // The host part ends where the HTTP client ends it, at the first `/`, `?` or `#`.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    local_authority(authority)
}

/// `authority` is exactly this computer's name with at most a port. No user name goes before it
/// and no stray character after it, as URL parsers don't all read those the same way.
fn local_authority(authority: &str) -> bool {
    let (host, port) = match authority.strip_prefix('[') {
        Some(inner) => {
            let Some((ip, after)) = inner.split_once(']') else { return false };
            if ip != "::1" {
                return false;
            }
            ("[::1]", after)
        }
        None => {
            let end = authority.find(':').unwrap_or(authority.len());
            authority.split_at(end)
        }
    };
    let port_ok = match port.strip_prefix(':') {
        Some(digits) => digits.bytes().all(|b| b.is_ascii_digit()) && digits.parse::<u16>().is_ok(),
        None => port.is_empty(),
    };
    port_ok && matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// The default key policy, with explicit consent for this endpoint's plain HTTP connection.
pub fn key_allowed_for(url: &str, allow_insecure_http: bool) -> bool {
    key_safe_for(url) || (allow_insecure_http && url.trim().to_ascii_lowercase().starts_with("http://"))
}

/// A base URL the API backend accepts: `http(s)://host…`, without a trailing slash.
pub fn normalize_url(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/').to_string();
    let lower = u.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) || u.len() < 10 || u.contains(char::is_whitespace) {
        return Err(tr!("ui.ai_bad_url").to_string());
    }
    Ok(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_go_only_over_https_or_to_this_computer() {
        assert!(key_safe_for("https://api.openai.com/v1"));
        assert!(key_safe_for("https://api.mammouth.ai/v1"));
        assert!(key_safe_for("https://api.cheaperinference.com/v1"));
        assert!(key_safe_for("https://llmtr.com/v1"));
        assert!(key_safe_for("http://localhost:11434/v1"));
        assert!(key_safe_for("http://127.0.0.1:1234/v1"));
        assert!(key_safe_for("http://[::1]:8080/v1"));
        assert!(!key_safe_for("http://192.168.1.20:11434/v1"));
        assert!(!key_safe_for("http://localhost.evil.example/v1"));
        assert!(!key_safe_for("http://user@evil.example/v1"));
        assert!(!key_safe_for("ftp://x"));
    }

    /// Plain HTTP only reaches this computer: the check reads the host where the HTTP client does,
    /// and takes nothing around the name that URL parsers could read differently.
    #[test]
    fn a_key_over_http_needs_a_url_that_can_only_mean_this_computer() {
        for url in [
            "http://localhost",
            "HTTP://LOCALHOST:11434/v1",
            " http://localhost:11434/v1/ ",
            "http://127.0.0.1:1234/v1?x=1",
            "http://[::1]/v1",
            "http://[::1]:8080/v1",
            "http://localhost:65535/@models",
        ] {
            assert!(key_safe_for(url), "{url}");
        }
        for url in [
            "http://evil.example#@localhost/v1",
            "http://evil.example?@localhost/v1",
            "http://evil.example/@localhost/v1",
            "http://evil.example\\@localhost/v1",
            "http://localhost\\@evil.example/v1",
            "http://localhost\\.evil.example/v1",
            "http://localhost@evil.example/v1",
            "http://localhost:1234@evil.example/v1",
            "http://user@localhost/v1",
            "http://user:secret@localhost:1234/v1",
            "http://[::1]@evil.example/v1",
            "http://[::1].evil.example/v1",
            "http://[::1]evil.example/v1",
            "http://[::2]/v1",
            "http://[::1/v1",
            "http://127.0.0.1.evil.example/v1",
            "http://localhost.evil.example:1234/v1",
            "http://localhost:80.evil.example/v1",
            "http://localhost:abc/v1",
            "http://localhost:/v1",
            "http://localhost:65536/v1",
            "http://local\thost.evil.example/v1",
            "http://localhost evil.example/v1",
            "http://localhost%2eevil.example/v1",
            "http://",
            "http:///localhost/v1",
            "http:/localhost/v1",
            "//localhost/v1",
            "localhost:1234/v1",
        ] {
            assert!(!key_safe_for(url), "{url}");
        }
    }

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
    fn endpoint_kinds_keep_their_protocol_and_providers() {
        assert_eq!(serde_json::to_string(&Kind::Api).unwrap(), "\"api\"");
        assert_eq!(serde_json::to_string(&Kind::Anthropic).unwrap(), "\"anthropic\"");
        assert_eq!(serde_json::from_str::<Kind>("\"anthropic\"").unwrap(), Kind::Anthropic);
        assert!(Kind::Anthropic.is_api() && !Kind::Acp.is_api());
        assert!(Kind::Acp.protocol().is_none());
        assert_eq!(Kind::Anthropic.protocol(), Some(Protocol::Anthropic));
        assert_eq!(Protocol::Anthropic.kind(), Kind::Anthropic);
        assert_eq!(Kind::Api.id(), "api");
        assert_eq!(Kind::Anthropic.id(), "anthropic");
        assert_eq!(PROVIDERS.first().map(|p| p.name), Some("Ollama"), "the Add dialog opens with Ollama");
        assert_eq!(PROVIDERS.last().map(|p| p.name), Some("OpenRouter"));
        let provider = |name: &str| PROVIDERS.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("provider {name}"));
        let url = |name: &str, protocol: ApiProtocol| {
            provider(name).protocol(protocol).map(|p| p.base_url).unwrap_or_else(|| panic!("{name} offers {protocol:?}"))
        };
        for p in PROVIDERS {
            assert!(!p.name.is_empty() && !p.protocols.is_empty(), "{}", p.name);
            assert_eq!(PROVIDERS.iter().filter(|other| other.name == p.name).count(), 1, "one provider named {}", p.name);
            for entry in p.protocols {
                assert_eq!(normalize_url(entry.base_url).as_deref(), Ok(entry.base_url), "{} {:?}", p.name, entry.protocol);
                assert!(key_safe_for(entry.base_url), "{} {:?}", p.name, entry.protocol);
                assert_eq!(
                    p.protocols.iter().filter(|other| other.protocol == entry.protocol).count(),
                    1,
                    "{} lists {:?} once",
                    p.name,
                    entry.protocol
                );
            }
        }
        assert_eq!(url("Rapid-MLX", ApiProtocol::OpenAiChat), "http://localhost:8000/v1");
        assert_eq!(url("OpenClaw", ApiProtocol::OpenAiChat), "http://localhost:18789/v1");
        assert_eq!(url("Mammouth AI", ApiProtocol::OpenAiChat), "https://api.mammouth.ai/v1");
        assert_eq!(url("Mistral AI", ApiProtocol::OpenAiChat), "https://api.mistral.ai/v1");
        assert_eq!(url("Mistral AI", ApiProtocol::OpenAiResponses), "https://api.mistral.ai/v1");
        assert_eq!(url("LLMTR", ApiProtocol::OpenAiChat), "https://llmtr.com/v1");
        assert_eq!(url("Morse", ApiProtocol::OpenAiChat), "https://inference.trymorse.ai/v1");
        assert_eq!(url("Atlas Cloud", ApiProtocol::OpenAiChat), "https://api.atlascloud.ai/v1");
        assert_eq!(url("Atlara", ApiProtocol::OpenAiChat), "https://api.atlara.ai/v1");
        assert_eq!(url("bf16.ai", ApiProtocol::OpenAiChat), "https://api.bf16.ai/v1");
        assert_eq!(url("Hopscotch", ApiProtocol::OpenAiChat), "https://api.hopscotchlabs.ai/v1");
        // #11816: Google's OpenAI-compatible endpoint, with the key sent only over HTTPS.
        assert_eq!(url("Google Gemini", ApiProtocol::OpenAiChat), "https://generativelanguage.googleapis.com/v1beta/openai");
        assert_eq!(provider("Google Gemini").protocols.len(), 1, "native Gemini is a separate follow-up");
        assert_eq!(url("Cheaper Inference", ApiProtocol::OpenAiChat), "https://api.cheaperinference.com/v1");
        assert_eq!(url("UnoRouter", ApiProtocol::OpenAiChat), "https://api.unorouter.com/v1");
        // #20006: AI/ML API, OpenAI-compatible over HTTPS, just before OpenRouter.
        let at = |name: &str| PROVIDERS.iter().position(|p| p.name == name);
        let aimlapi = at("AI/ML API").expect("AI/ML API provider");
        assert_eq!(PROVIDERS[aimlapi].protocols[0].base_url, "https://api.aimlapi.com/v1");
        assert_eq!(Some(aimlapi + 1), at("OpenRouter"));
        assert_eq!(provider("OpenAI").default_protocol(), ApiProtocol::OpenAiChat);
        assert_eq!(url("OpenAI", ApiProtocol::OpenAiResponses), OPENAI_API_BASE);
        assert_eq!(url("Ollama", ApiProtocol::OpenAiChat), "http://localhost:11434/v1");
        assert_eq!(url("Ollama", ApiProtocol::OpenAiResponses), "http://localhost:11434/v1");
        assert_eq!(url("LM Studio", ApiProtocol::OpenAiResponses), "http://localhost:1234/v1");
        assert_eq!(url("OpenRouter", ApiProtocol::OpenAiResponses), "https://openrouter.ai/api/v1");
        assert_eq!(provider("Anthropic").protocols.len(), 1);
        assert_eq!(provider("Anthropic").default_protocol(), ApiProtocol::AnthropicMessages);
        assert_eq!(url("Anthropic", ApiProtocol::AnthropicMessages), "https://api.anthropic.com/v1");
        for (name, chat, anthropic) in [
            ("DeepSeek", "https://api.deepseek.com", "https://api.deepseek.com/anthropic"),
            ("Qwen", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", "https://dashscope-intl.aliyuncs.com/apps/anthropic"),
        ] {
            assert_eq!(provider(name).default_protocol(), ApiProtocol::OpenAiChat, "{name} defaults to OpenAI Chat Completions");
            assert_eq!(url(name, ApiProtocol::OpenAiChat), chat);
            assert_eq!(url(name, ApiProtocol::AnthropicMessages), anthropic);
        }
        assert_eq!(provider("OpenCode Go").protocols.len(), 1);
        assert_eq!(provider("OpenCode Go").default_protocol(), ApiProtocol::OpenCodeGoAuto);
        assert_eq!(url("OpenCode Go", ApiProtocol::OpenCodeGoAuto), "https://opencode.ai/zen/go/v1");
        assert_eq!(
            CUSTOM_PROTOCOLS.iter().map(|p| p.protocol).collect::<Vec<_>>(),
            [ApiProtocol::OpenAiChat, ApiProtocol::OpenAiResponses, ApiProtocol::AnthropicMessages],
            "a Custom URL chooses these protocols, not OpenCode Go's automatic routing"
        );
        assert!(CUSTOM_PROTOCOLS.iter().all(|p| p.base_url.is_empty()));
        assert!(provider_base_url(CUSTOM_PROVIDER, ApiProtocol::OpenAiChat).is_none());
    }

    #[test]
    fn stored_agents_keep_their_api_protocol_without_rewriting() {
        let old_chat: AgentConfig =
            serde_json::from_str(r#"{"id":"api-1","kind":"api","base_url":"https://api.openai.com/v1","model":"m"}"#).unwrap();
        assert_eq!(old_chat.api_protocol(), Some(ApiProtocol::OpenAiChat));
        let old_responses: AgentConfig =
            serde_json::from_str(r#"{"id":"api-2","kind":"api","base_url":"https://api.openai.com/v1","model":"m","openai_responses":true}"#)
                .unwrap();
        assert_eq!(old_responses.api_protocol(), Some(ApiProtocol::OpenAiResponses));
        assert!(old_responses.openai_responses, "the stored flag is not rewritten");
        let old_anthropic: AgentConfig =
            serde_json::from_str(r#"{"id":"anthropic-3","kind":"anthropic","base_url":"https://api.anthropic.com/v1","model":"m"}"#).unwrap();
        assert_eq!(old_anthropic.api_protocol(), Some(ApiProtocol::AnthropicMessages));
        let old_go: AgentConfig =
            serde_json::from_str(r#"{"id":"api-4","kind":"api","base_url":"https://opencode.ai/zen/go/v1","model":"m","openai_responses":true}"#)
                .unwrap();
        assert_eq!(old_go.api_protocol(), Some(ApiProtocol::OpenCodeGoAuto));
        let acp = AgentConfig { kind: Kind::Acp, ..Default::default() };
        assert_eq!(acp.api_protocol(), None);
        for protocol in ApiProtocol::ALL {
            // Keep the enum exhaustive if a new protocol is added.
            let config = AgentConfig {
                kind: protocol.kind(),
                base_url: "https://example.com/v1".into(),
                openai_responses: protocol.openai_responses(),
                ..Default::default()
            };
            if protocol != ApiProtocol::OpenCodeGoAuto {
                assert_eq!(config.api_protocol(), Some(protocol));
            }
        }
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
