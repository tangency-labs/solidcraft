//! The agents the chat can use: the installed ones it finds by itself (Claude Code, Codex,
//! Antigravity, OpenCode, …) and the ones the user adds (another ACP command, or an
//! OpenAI-compatible endpoint such as Ollama, LM Studio or OpenAI, or an Anthropic-compatible
//! one). Also the permission modes. Preferences only: no design data, no keys (those are in the
//! system keychain).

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
            Mode::Ask => "ui.ai_mode_ask",
            Mode::Edits => "ui.ai_mode_edits",
            Mode::All => "ui.ai_mode_all",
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
    pub fn service_tiers(self, base_url: &str, responses: bool) -> &'static [ServiceTier] {
        match self {
            Protocol::OpenAi if responses && !is_opencode_go(base_url) => &[ServiceTier::Default, ServiceTier::Fast, ServiceTier::Ultrafast],
            Protocol::OpenAi if base_url.trim().trim_end_matches('/').eq_ignore_ascii_case(OPENAI_API_BASE) => {
                &[ServiceTier::Default, ServiceTier::Fast]
            }
            _ => &[],
        }
    }
}

const OPENAI_API_BASE: &str = "https://api.openai.com/v1";

/// The service tier requested for an endpoint turn. Default lets the provider choose.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ServiceTier {
    #[default]
    Default,
    Fast,
    Ultrafast,
}

#[cfg(not(target_arch = "wasm32"))]
impl ServiceTier {
    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Fast => "fast",
            Self::Ultrafast => "ultrafast",
        }
    }

    pub fn label(self) -> &'static str {
        solidcraft_ui_text::tr(match self {
            Self::Default => "ui.agent_chat_service_tier_default",
            Self::Fast => "ui.agent_chat_service_tier_fast",
            Self::Ultrafast => "ui.agent_chat_service_tier_ultrafast",
        })
    }
}

/// Whether `base_url` is an OpenCode Go endpoint: model requests to all of them
/// carry `x-opencode-session` (the `zen/go` gateway and the per-model
/// `inference/go/...` endpoints alike). The model list and connection test are
/// plain GETs and send none.
pub fn is_opencode_go(base_url: &str) -> bool {
    let u = base_url.trim().to_ascii_lowercase();
    u.starts_with("https://opencode.ai/") && u.contains("/go")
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

pub struct ApiPreset {
    pub name: &'static str,
    pub base_url: &'static str,
}

/// OpenAI-compatible endpoints people use.
pub const OPENAI_PRESETS: &[ApiPreset] = &[
    ApiPreset { name: "Ollama", base_url: "http://localhost:11434/v1" },
    ApiPreset { name: "LM Studio", base_url: "http://localhost:1234/v1" },
    ApiPreset { name: "OpenClaw", base_url: "http://localhost:18789/v1" },
    ApiPreset { name: "OpenAI", base_url: OPENAI_API_BASE },
    ApiPreset { name: "Mistral AI", base_url: "https://api.mistral.ai/v1" },
    ApiPreset { name: "Google Gemini", base_url: "https://generativelanguage.googleapis.com/v1beta/openai" },
    ApiPreset { name: "Mammouth AI", base_url: "https://api.mammouth.ai/v1" },
    ApiPreset { name: "OpenCode Go", base_url: "https://opencode.ai/zen/go/v1" },
    ApiPreset { name: "DeepSeek", base_url: "https://api.deepseek.com" },
    ApiPreset { name: "Qwen", base_url: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1" },
    ApiPreset { name: "Cheaper Inference", base_url: "https://api.cheaperinference.com/v1" },
    // UnoRouter serves OpenAI-compatible chat completions and GET /v1/models (#17068).
    ApiPreset { name: "UnoRouter", base_url: "https://api.unorouter.com/v1" },
    ApiPreset { name: "LLMTR", base_url: "https://llmtr.com/v1" },
    // AI/ML API lists image, video and speech models too; the picker keeps the chat ones (#20006).
    ApiPreset { name: "AI/ML API", base_url: "https://api.aimlapi.com/v1" },
    ApiPreset { name: "OpenRouter", base_url: "https://openrouter.ai/api/v1" },
];

/// Anthropic-compatible endpoints people use. The base URL is the one their documentation calls
/// `ANTHROPIC_BASE_URL`: the `/v1` is added where needed.
pub const ANTHROPIC_PRESETS: &[ApiPreset] = &[
    ApiPreset { name: "Anthropic", base_url: "https://api.anthropic.com/v1" },
    ApiPreset { name: "DeepSeek", base_url: "https://api.deepseek.com/anthropic" },
    ApiPreset { name: "Qwen", base_url: "https://dashscope-intl.aliyuncs.com/apps/anthropic" },
];

/// The presets offered for an endpoint protocol.
pub fn presets(protocol: Protocol) -> &'static [ApiPreset] {
    match protocol {
        Protocol::OpenAi => OPENAI_PRESETS,
        Protocol::Anthropic => ANTHROPIC_PRESETS,
    }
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
        return Err(solidcraft_ui_text::tr("ui.ai_bad_url").to_string());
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
    fn endpoint_kinds_keep_their_protocol_and_presets() {
        assert_eq!(serde_json::to_string(&Kind::Api).unwrap(), "\"api\"");
        assert_eq!(serde_json::to_string(&Kind::Anthropic).unwrap(), "\"anthropic\"");
        assert_eq!(serde_json::from_str::<Kind>("\"anthropic\"").unwrap(), Kind::Anthropic);
        assert!(Kind::Anthropic.is_api() && !Kind::Acp.is_api());
        assert!(Kind::Acp.protocol().is_none());
        assert_eq!(Kind::Anthropic.protocol(), Some(Protocol::Anthropic));
        assert_eq!(Protocol::Anthropic.kind(), Kind::Anthropic);
        assert_eq!(Kind::Api.id(), "api");
        assert_eq!(Kind::Anthropic.id(), "anthropic");
        assert!(presets(Protocol::OpenAi).iter().all(|p| !p.name.is_empty() && p.base_url.starts_with("http")));
        assert!(presets(Protocol::OpenAi).iter().any(|p| p.name == "Mammouth AI" && key_safe_for(p.base_url)));
        assert!(presets(Protocol::OpenAi).iter().any(|p| p.name == "Mistral AI" && p.base_url == "https://api.mistral.ai/v1"));
        assert!(presets(Protocol::OpenAi).iter().any(|p| p.name == "LLMTR" && key_safe_for(p.base_url)));
        // #11816: Google's OpenAI-compatible endpoint, with the key sent only over HTTPS.
        assert!(presets(Protocol::OpenAi).iter().any(|p| p.name == "Google Gemini"
            && p.base_url == "https://generativelanguage.googleapis.com/v1beta/openai"
            && key_safe_for(p.base_url)));
        assert!(presets(Protocol::OpenAi).iter().any(|p| p.name == "Cheaper Inference" && key_safe_for(p.base_url)));
        assert!(
            presets(Protocol::OpenAi)
                .iter()
                .any(|p| p.name == "UnoRouter" && p.base_url == "https://api.unorouter.com/v1" && key_safe_for(p.base_url))
        );
        assert!(!presets(Protocol::Anthropic).iter().any(|p| p.name == "UnoRouter"), "this preset uses OpenAI-compatible chat completions");
        // #20006: AI/ML API, OpenAI-compatible over HTTPS, just before OpenRouter.
        let at = |name: &str| OPENAI_PRESETS.iter().position(|p| p.name == name);
        let aimlapi = at("AI/ML API").expect("AI/ML API preset");
        assert_eq!(OPENAI_PRESETS[aimlapi].base_url, "https://api.aimlapi.com/v1");
        assert!(key_safe_for(OPENAI_PRESETS[aimlapi].base_url));
        assert_eq!(Some(aimlapi + 1), at("OpenRouter"));
        assert!(!presets(Protocol::Anthropic).iter().any(|p| p.name == "AI/ML API"));
        assert!(presets(Protocol::Anthropic).iter().any(|p| p.base_url == "https://api.anthropic.com/v1"));
        for name in ["DeepSeek", "Qwen"] {
            assert!(presets(Protocol::OpenAi).iter().any(|p| p.name == name), "OpenAI-compatible preset for {name}");
            assert!(presets(Protocol::Anthropic).iter().any(|p| p.name == name), "Anthropic-compatible preset for {name}");
        }
        assert!(presets(Protocol::Anthropic).iter().any(|p| p.base_url == "https://api.deepseek.com/anthropic"));
        assert!(presets(Protocol::Anthropic).iter().any(|p| p.base_url == "https://dashscope-intl.aliyuncs.com/apps/anthropic"));
    }

    /// The first preset is the one an Add dialog opens with, and the one taken for Ollama.
    #[test]
    fn ollama_stays_the_first_preset_and_every_preset_can_take_a_key() {
        assert_eq!(OPENAI_PRESETS.first().map(|p| p.name), Some("Ollama"));
        assert_eq!(OPENAI_PRESETS.last().map(|p| p.name), Some("OpenRouter"));
        assert!(OPENAI_PRESETS.iter().any(|p| p.name == "OpenClaw"));
        for preset in OPENAI_PRESETS.iter().chain(ANTHROPIC_PRESETS) {
            assert_eq!(normalize_url(preset.base_url).as_deref(), Ok(preset.base_url), "{}", preset.name);
            assert!(key_safe_for(preset.base_url), "{}", preset.name);
        }
    }
}
