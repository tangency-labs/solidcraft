//! The seam between the chat panel and whatever answers it. The panel (conversation, sign-in,
//! approvals, turns, undo, the tool gate) only talks to a [`ChatBackend`]; the first backend is
//! [`crate::agent_chat::acp_client::AcpBackend`], which drives an agent the user already has over
//! the Agent Client Protocol. Another backend (one that calls a model API itself, say) slots in
//! by implementing the trait and sending its tool calls into [`StartContext::tools`]: they then
//! pass the same gate, count against the same per-turn limit and undo as one step, exactly like
//! the ACP agent's.

use serde_json::Value;

use super::Picture;
pub use super::acp::{AuthMethod, PermissionOption, ToolStatus};
pub use super::acp::{ConfigChoice, ConfigOption};

/// A connection test keeps authentication failures distinct from transport or protocol errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestError {
    AuthRequired,
    Other(String),
}

impl TestError {
    pub fn message(&self) -> &str {
        match self {
            Self::AuthRequired => tr!("ui.agent_chat_state_auth"),
            Self::Other(message) => message,
        }
    }
}

/// One part of a message to the agent.
#[derive(Clone, Debug, PartialEq)]
pub enum PromptPart {
    Text(String),
    /// A picture of the design (PNG), sent only to agents that take images.
    Image {
        mime: String,
        base64: String,
    },
    /// A file the agent reads as a document (a PDF), sent only to agents that take documents.
    Document {
        name: String,
        /// Where it is on this machine (a `file://` link).
        uri: String,
        mime: String,
        base64: String,
    },
}

/// Token and context-window usage reported by a backend (ACP `usage_update` or API `usage`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub context_window: Option<u64>,
    /// Effective auto-compaction window when smaller than [`Self::context_window`]
    /// (for example Claude Code's `autoCompactWindow` or `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`).
    pub compact_window: Option<u64>,
}

impl Usage {
    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none() && self.output_tokens.is_none() && self.context_window.is_none() && self.compact_window.is_none()
    }

    /// Overlay any present fields from `next` onto `self`.
    pub fn merge(&mut self, next: Usage) {
        if next.input_tokens.is_some() {
            self.input_tokens = next.input_tokens;
        }
        if next.output_tokens.is_some() {
            self.output_tokens = next.output_tokens;
        }
        if next.context_window.is_some() {
            self.context_window = next.context_window;
        }
        if next.compact_window.is_some() {
            self.compact_window = next.compact_window;
        }
    }
}

/// What a backend reports to the panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Whether the agent takes documents (PDFs) in a message; sent before [`Event::Ready`].
    Documents(bool),
    /// Whether SolidCraft tools were offered by the backend.
    ToolsAvailable(bool),
    /// Ready for a message. `agent`: its name and version; `images`: it takes pictures.
    Ready {
        agent: String,
        images: bool,
    },
    /// Text it streams (`thought`: its reasoning, shown dimmed).
    Text {
        thought: bool,
        text: String,
    },
    /// A new tool call, or news about one (`input`: its arguments, when the agent says).
    Tool {
        id: String,
        title: Option<String>,
        kind: Option<String>,
        status: Option<ToolStatus>,
        input: Option<Value>,
        output: Option<String>,
        /// The pictures it returned, when this news has any.
        pictures: Option<Vec<Picture>>,
    },
    /// The first bytes of a picture call `id` returned, the rest left out on the way.
    CutPicture {
        id: String,
        head: Vec<u8>,
    },
    /// Pictures the agent put in its answer.
    Pictures(Vec<Picture>),
    /// Its plan, replaced whole: each entry with its status.
    Plan(Vec<(String, String)>),
    /// It asks before running something of its own; answered with [`ChatBackend::answer_permission`].
    Permission {
        key: u64,
        title: String,
        /// The tool call's kind, as the agent gives it.
        kind: Option<String>,
        options: Vec<PermissionOption>,
        /// The path it would read, when it is one of Claude Code's own read tools
        /// ([`super::acp::read_path`]).
        reads: Option<std::path::PathBuf>,
        /// The file it would write, when it is one of Claude Code's own write tools
        /// ([`super::acp::write_path`]).
        writes: Option<std::path::PathBuf>,
        /// The plan it asks the user to approve ([`super::acp::plan_text`]).
        plan: Option<String>,
        /// Which of Claude Code's own tools it asks about, when the Claude adapter says
        /// ([`super::acp::ClaudeCalls`]), whatever command started it.
        claude_tool: Option<String>,
    },
    /// One of Claude Code's read or write tools completed without asking first, which its session's ask
    /// rule forbids ([`super::acp::ClaudeCalls`]): the panel stops the message and says so.
    Unasked {
        tool: String,
    },
    /// It needs the user to sign in; `methods` are its own ways to do so.
    AuthRequired {
        methods: Vec<AuthMethod>,
    },
    /// What it says about its login.
    AuthStatus(String),
    /// Its own modes (an ACP agent's `modes`: ask, accept edits, plan, …) and the current one.
    Modes {
        current: String,
        available: Vec<(String, String)>,
    },
    /// Its models (empty `available`: only the current one changed).
    Models {
        current: String,
        available: Vec<super::acp::ModelInfo>,
    },
    /// Why an endpoint's models could not be listed (`None`: they could). It comes before the
    /// [`Event::Models`] of that listing, which then holds only the configured model.
    ModelsNote(Option<String>),
    /// The agent refused the model it was just sent, and says why.
    ModelRejected(String),
    ConfigOptions(Vec<ConfigOption>),
    ConfigOptionFinished {
        id: String,
        result: Result<Vec<ConfigOption>, String>,
    },
    /// Token and context-window usage reported by the backend.
    Usage(Usage),
    /// The message is answered (`reason`: why it stopped, empty for a normal end).
    TurnEnded {
        reason: String,
    },
    /// Something failed; the backend is still running unless [`Event::Exited`] follows.
    Error(String),
    /// It ended; its last error output.
    Exited {
        tail: Vec<String>,
    },
}

/// What a backend gets to start.
pub struct StartContext {
    /// Its working folder: an empty folder of SolidCraft's own, not the user's files.
    pub cwd: std::path::PathBuf,
    /// The MCP server that reaches this window (`solidcraft-cli mcp --connect` to the chat's own
    /// endpoint), for backends that start MCP servers; `None` when it could not be set up.
    pub bridge: Option<super::acp::McpBridge>,
    /// Where tool calls run in process go, for backends that run their own tool loop.
    pub tools: Option<std::sync::mpsc::Sender<crate::ControlRequest>>,
    /// Wakes the window when something arrives.
    pub wake: Box<dyn Fn() + Send + Sync>,
}

/// A chat backend. Methods never block the frame; replies arrive through [`ChatBackend::poll`].
pub trait ChatBackend {
    /// What arrived since the last call.
    fn poll(&mut self) -> Vec<Event>;
    /// Send a message (the panel only sends one after [`Event::Ready`] and while no turn runs).
    fn prompt(&mut self, parts: &[PromptPart]);
    /// Stop the message being answered; open permission questions count as cancelled.
    fn cancel(&mut self);
    /// Release the old conversation and start a fresh one; [`Event::Ready`] follows.
    /// A message being answered is cancelled first. Process backends may restart their agent.
    fn new_session(&mut self);
    /// The user's custom instructions (#8220), added to the system note of every session that
    /// starts after this call. The panel sets them before the first session and before New chat.
    fn set_instructions(&mut self, _text: &str) {}
    /// The user's configured allowed folders (#20326), forwarded to the MCP bridge of every
    /// session that starts after this call. The panel updates them before New chat.
    fn set_allow_paths(&mut self, _paths: &[std::path::PathBuf]) {}
    /// Answer an [`Event::Permission`] with one of its options (`None`: cancelled).
    fn answer_permission(&mut self, key: u64, option: Option<&str>);
    /// Ask the backend to sign in by itself with one of its methods (it opens the browser).
    fn authenticate(&mut self, method: &str);
    /// Use one of the models it reported in [`Event::Models`].
    fn set_model(&mut self, _model: &str) {}
    /// Switch to one of the modes it reported in [`Event::Modes`].
    fn set_mode(&mut self, _mode: &str) {}
    /// An endpoint's new request timeout, in seconds, from the next request on.
    fn set_request_timeout(&mut self, _secs: u64) {}
    /// An endpoint's new reasoning effort (empty: send nothing), from the next request on.
    fn set_reasoning_effort(&mut self, _effort: &str) {}
    /// The endpoint's requested service tier, starting on the next turn.
    #[cfg(not(target_arch = "wasm32"))]
    fn set_service_tier(&mut self, _tier: super::agents::ServiceTier) {}
    fn set_config_option(&mut self, _id: &str, _value: &str) {}
    /// Its process, for status and tests.
    fn pid(&self) -> Option<u32> {
        None
    }
    /// The tool call it is on, or was on last, counted from 1: only a backend that sends the calls
    /// itself, one at a time, knows it.
    fn tool_call(&self) -> Option<u64> {
        None
    }
    /// It gave up on this one of those calls without an answer: its tools may still be in it, and
    /// undo its steps long after the message ended.
    fn call_left_behind(&self, _call: u64) -> bool {
        false
    }
    /// It is Claude Code's adapter, as its command said when it started (its read tools are on
    /// only then, [`super::acp::CLAUDE_ASK_TOOLS`]).
    fn claude_code(&self) -> bool {
        false
    }
    /// End it and everything it started. `wait`: block until done (quitting).
    fn shutdown(&mut self, wait: bool);
    /// Begin ending the backend and return a join handle to wait on concurrently with other tabs
    /// when quitting (#25422). The default runs [`Self::shutdown`] synchronously.
    #[cfg(not(target_arch = "wasm32"))]
    fn shutdown_async(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.shutdown(true);
        None
    }
}

/// One HTTP request of the API backend (the desktop host sends it; nothing else in the chat
/// reaches the network).
#[derive(Clone, Debug, PartialEq)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout_s: u64,
}

/// Sends an [`HttpRequest`]: the status and the body, or why it failed.
pub type HttpFn = std::sync::Arc<dyn Fn(&HttpRequest) -> Result<(u16, Vec<u8>), String> + Send + Sync>;

/// Result of a streaming [`HttpRequest`].
///
/// When `streamed` is `true`, SSE lines were delivered to the callback as they arrived and `body`
/// is empty. When `streamed` is `false` (for example, a non-200 status or a server that answered
/// with `application/json` instead of `text/event-stream`), `body` holds the complete response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpStreamResponse {
    pub status: u16,
    pub content_type: String,
    pub streamed: bool,
    pub body: Vec<u8>,
}

/// Sends an [`HttpRequest`], streaming lines through `on_line` when the server responds with
/// `text/event-stream`. Returning `false` from `on_line` stops reading early (e.g. on cancel).
pub type HttpStreamFn = std::sync::Arc<dyn Fn(&HttpRequest, &mut dyn FnMut(&str) -> bool) -> Result<HttpStreamResponse, String> + Send + Sync>;

/// Wraps a plain [`HttpFn`] into an [`HttpStreamFn`] fallback so WASM, test stubs, and mocks
/// without a streaming transport continue to work with zero changes.
pub fn http_stream_fallback(http: HttpFn) -> HttpStreamFn {
    std::sync::Arc::new(move |req: &HttpRequest, _on_line: &mut dyn FnMut(&str) -> bool| {
        let (status, body) = http(req)?;
        Ok(HttpStreamResponse { status, content_type: "application/json".to_string(), streamed: false, body })
    })
}

/// The system keychain (the desktop host's), for API keys: never in the preferences.
pub trait Secrets: Send + Sync {
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn set(&self, id: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, id: &str) -> Result<(), String>;
}

/// Standard base64 with padding (RFC 4648), for pictures in messages.
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk.first().copied().unwrap_or(0), chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(T.get(((n >> shift) & 63) as usize).copied().unwrap_or(b'A')));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_digit(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Whether `data` is canonical non-empty standard base64 (RFC 4648) with at most two trailing `=`.
fn is_valid_base64(data: &str) -> bool {
    let bytes = data.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return false;
    }
    let padding = if bytes.ends_with(b"==") {
        2
    } else if bytes.ends_with(b"=") {
        1
    } else {
        0
    };
    let payload_len = bytes.len() - padding;
    if payload_len == 0 || !bytes[..payload_len].iter().all(|&b| base64_digit(b).is_some()) {
        return false;
    }
    if padding > 0 {
        let Some(last) = base64_digit(bytes[payload_len - 1]) else { return false };
        let mask = if padding == 2 { 0x0f } else { 0x03 };
        if last & mask != 0 {
            return false;
        }
    }
    true
}

/// Decodes up to `max_bytes` leading bytes of a validated standard base64 string.
fn decode_base64_prefix(data: &str, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(max_bytes);
    for chunk in data.as_bytes().as_chunks::<4>().0 {
        if out.len() >= max_bytes {
            break;
        }
        let Some(d0) = base64_digit(chunk[0]) else { break };
        let Some(d1) = base64_digit(chunk[1]) else { break };
        let pad = if chunk[2] == b'=' {
            2
        } else if chunk[3] == b'=' {
            1
        } else {
            0
        };
        let d2 = if pad < 2 { base64_digit(chunk[2]).unwrap_or(0) } else { 0 };
        let d3 = if pad == 0 { base64_digit(chunk[3]).unwrap_or(0) } else { 0 };
        let n = (u32::from(d0) << 18) | (u32::from(d1) << 12) | (u32::from(d2) << 6) | u32::from(d3);
        let take = (3 - pad).min(max_bytes - out.len());
        for i in 0..take {
            out.push(((n >> (16 - i * 8)) & 0xff) as u8);
        }
    }
    out
}

fn matches_image_header(mime_type: &str, header: &[u8]) -> bool {
    match mime_type {
        "image/png" => header.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => header.starts_with(&[0xff, 0xd8, 0xff]),
        "image/gif" => header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a"),
        "image/webp" => header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WEBP".as_slice()),
        _ => false,
    }
}

/// A picture in a message, checked but still in base64: its MIME type as the protocols spell it and
/// its data. `None` when it is no PNG, JPEG, GIF or WebP, longer than `max` characters, or not the
/// kind of picture it says it is.
pub fn picture_data<'a>(mime: &str, data: &'a str, max: usize) -> Option<(&'static str, &'a str)> {
    let mime = match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        _ => return None,
    };
    let data = data.trim();
    (data.len() <= max && is_valid_base64(data) && matches_image_header(mime, &decode_base64_prefix(data, 12))).then_some((mime, data))
}

/// A picture in a message as its encoded bytes, when the conversation can show it ([`picture_data`]).
pub fn read_picture(mime: &str, data: &str) -> Option<Vec<u8>> {
    let (_, data) = picture_data(mime, data, super::MAX_PICTURE_BYTES / 3 * 4)?;
    Some(decode_base64_prefix(data, data.len() / 4 * 3))
}

/// Fewest first bytes that tell one picture from another: a PNG starts with its size and settings.
const MIN_HEAD: usize = 4 << 10;

/// The bytes of base64 text that was cut off somewhere, when they are enough to know a picture by.
pub fn base64_head(data: &str) -> Option<Vec<u8>> {
    let head = decode_base64_prefix(data, data.len() / 4 * 3);
    (head.len() >= MIN_HEAD).then_some(head)
}

/// A message's parts as ACP content blocks.
pub fn content_blocks(parts: &[PromptPart]) -> Vec<Value> {
    parts
        .iter()
        .map(|p| match p {
            PromptPart::Text(t) => serde_json::json!({"type": "text", "text": t}),
            PromptPart::Image { mime, base64 } => serde_json::json!({"type": "image", "mimeType": mime, "data": base64}),
            PromptPart::Document { uri, mime, base64, .. } => {
                serde_json::json!({"type": "resource", "resource": {"uri": uri, "mimeType": mime, "blob": base64}})
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_rfc_examples() {
        for (i, o) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")]
        {
            assert_eq!(base64(i.as_bytes()), o);
        }
    }

    #[test]
    fn a_picture_is_read_only_when_it_is_the_kind_it_says() {
        let png: Vec<u8> = b"\x89PNG\r\n\x1a\n".iter().copied().chain(0..=255).collect();
        for cut in 0..3 {
            let bytes = &png[..png.len() - cut];
            assert_eq!(read_picture("image/png", &base64(bytes)).as_deref(), Some(bytes), "every padding decodes whole");
        }
        let data = base64(&png);
        assert_eq!(read_picture(" IMAGE/PNG ", &format!("{data}\n")), Some(png.clone()));
        assert_eq!(read_picture("image/jpeg", &data), None, "a PNG that says it is a JPEG");
        assert_eq!(read_picture("image/svg+xml", &data), None);
        assert_eq!(read_picture("image/png", ""), None);
        assert_eq!(read_picture("image/png", &data[1..]), None, "not base64");
        assert_eq!(read_picture("image/png", &format!("{}é===", &data[..data.len() - 5])), None);
        let mut big = png;
        big.resize(super::super::MAX_PICTURE_BYTES + 3, 0);
        assert_eq!(read_picture("image/png", &base64(&big)), None, "over the size the chat keeps");
    }

    #[test]
    fn pictures_go_as_image_blocks() {
        let b = content_blocks(&[PromptPart::Text("hi".into()), PromptPart::Image { mime: "image/png".into(), base64: "AA==".into() }]);
        assert_eq!(b[1]["type"], "image");
        assert_eq!(b[1]["mimeType"], "image/png");
    }

    #[test]
    fn documents_go_as_embedded_resources() {
        let doc = PromptPart::Document {
            name: "brief.pdf".into(),
            uri: "file:///a/brief.pdf".into(),
            mime: "application/pdf".into(),
            base64: "AA==".into(),
        };
        let b = content_blocks(&[doc]);
        assert_eq!(b[0]["type"], "resource");
        assert_eq!(b[0]["resource"]["uri"], "file:///a/brief.pdf");
        assert_eq!(b[0]["resource"]["mimeType"], "application/pdf");
        assert_eq!(b[0]["resource"]["blob"], "AA==");
    }
}
