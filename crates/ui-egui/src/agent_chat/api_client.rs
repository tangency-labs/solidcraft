//! The API backend (desktop only): a model behind an endpoint SolidCraft talks to itself, either
//! OpenAI-compatible (Ollama, LM Studio, OpenAI, any URL the user gives) or Anthropic-compatible
//! (the Anthropic Messages API, or an endpoint that speaks it). SolidCraft runs the tool loop
//! itself, with the same tools the ACP agents get: it starts the same MCP server (`solidcraft-cli
//! mcp --connect` to the chat's own endpoint) and is its client, so every tool call passes the
//! same gate, limits and folder checks. The key, when there is one, comes from the system keychain
//! for this connection only.
//!
//! The loop runs on a thread of its own: a model request can take a while.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::MODEL_LIST_CAP;
use super::acp::ModelInfo;
use super::agents::{Protocol, ServiceTier};
use super::backend::{ChatBackend, Event, HttpFn, HttpRequest, HttpStreamFn, PromptPart, StartContext, ToolStatus, Usage};
use super::process::{AgentProcess, FromAgent, ProcessHandle};

/// Longest tool result handed back to the model.
const MAX_TOOL_TEXT: usize = 20_000;
/// Most images kept from a single MCP tool result (e.g. `screenshot` or `compare_picture`).
const MAX_TOOL_IMAGES: usize = 4;
/// Largest base64 payload kept for one tool-result image (5 MB, matching `attach::MAX_SENT_BYTES`).
const MAX_TOOL_IMAGE_BASE64: usize = 5_000_000;
/// Longest name kept for a listed model.
const MODEL_NAME_CAP: usize = 256;
/// Messages kept in the conversation (the system note stays).
const MAX_HISTORY: usize = 240;
/// Pictures, and PDFs, kept from earlier messages in the conversation (the newest message keeps
/// all of its own). The whole history goes with every request (up to `MAX_REQUESTS_PER_TURN` per
/// message), so older ones are swapped for a short note: otherwise each attached view or file
/// makes every later request bigger, until the endpoint refuses it.
const MAX_HISTORY_IMAGES: usize = 2;
/// What an older view becomes in the history.
const DROPPED_VIEW_NOTE: &str = "[an earlier picture of the view, removed to keep the request small]";
/// What an older PDF becomes in the history.
const DROPPED_DOCUMENT_NOTE: &str = "[an earlier PDF, removed to keep the request small]";
const DROPPED_THINKING_NOTE: &str = "[earlier reasoning, removed with older history]";
/// The pictures and PDFs one request may carry, as sent (base64): 18 MB of files. It leaves room
/// for the words under Anthropic's 32 MB request limit and OpenAI's 32 MB of files per request.
/// Older ones go first; a message whose own are over it is refused before it is sent.
const MAX_REQUEST_MEDIA: usize = 24 * 1024 * 1024;
/// Prompt accompanying tool-result images in OpenAI Chat Completions, where `role: "tool"`
/// only accepts string content across many providers.
const TOOL_IMAGES_NOTE: &str = "Images returned by the preceding tool call(s):";
/// Fallback string when an MCP tool returns only image(s) with no text block.
const TOOL_IMAGE_FALLBACK_TEXT: &str = "[a picture of the view]";
/// How long one tool call may take (it may wait for the user's Allow, declined after four
/// minutes). It does not depend on the endpoint's request timeout: a tool call is SolidCraft's own
/// work and the user's answer, never a wait for the model, so a longer request timeout does not
/// need a longer tool timeout.
const TOOL_TIMEOUT: Duration = Duration::from_secs(330);
/// How long a tool call that was told to stop may take to undo what it did and answer. The message
/// goes on until then: once it has ended, the app refuses the undo too. A step already computing
/// finishes first; past this time the message ends without it.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
/// What a call stopped by the user says when nothing better is known.
const CANCELLED: &str = "cancelled by the user";
/// How often a waiting request or tool call looks at the cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(40);
/// The Anthropic Messages API requires `max_tokens`; it caps one answer, which is plenty for a
/// chat reply and for the tool calls in it.
const ANTHROPIC_MAX_TOKENS: u64 = 8192;
/// The API version sent to Anthropic-compatible endpoints. It is the version every such endpoint
/// knows: DeepSeek ignores it, Qwen does not require it, and the Claude API still accepts it.
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// The connection test's own timeout: it asks for a token or two, not a whole answer.
const TEST_TIMEOUT_S: u64 = 60;

/// Tools the Assistant gate refuses, so the model must not be offered them.
const HIDDEN_TOOLS: &[&str] = &[
    "agent_cursor",
    "assistant_list",
    "assistant_read",
    "assistant_reset",
    "assistant_send",
    "assistant_stop",
    "assistant_wait",
    "crash_reports",
    "documents",
    "preferences",
    "quit_app",
];

/// Chat counter for OpenCode Go session IDs, next to the wall clock below.
static GO_SESSION_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Counter for synthesized Gemini call ids; unique across rounds so a later
/// answer maps back to the right function name (see `go_call_names`).
static GO_GEMINI_CALL_COUNTER: AtomicU64 = AtomicU64::new(1);

/// The host portion of an `http(s)://...` URL, without scheme, userinfo, port, or path.
fn url_host(url: &str) -> Option<&str> {
    let after_scheme = url.trim().split_once("://").map(|(_, rest)| rest)?;
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    if let Some(inner) = host_port.strip_prefix('[') {
        inner.split_once(']').map(|(ip, _)| ip)
    } else {
        Some(host_port.split(':').next().unwrap_or(""))
    }
}

/// Whether `base_url` points at OpenRouter (`openrouter.ai` or a subdomain).
fn is_openrouter(base_url: &str) -> bool {
    url_host(base_url).is_some_and(|host| {
        let h = host.to_ascii_lowercase();
        h == "openrouter.ai" || h.ends_with(".openrouter.ai")
    })
}

/// Whether `model` names an Anthropic / Claude model (e.g. `anthropic/claude-haiku-5.5` or
/// `claude-opus-4-6`).
fn is_anthropic_model(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.starts_with("anthropic/") || m.starts_with("claude") || m.contains("/claude")
}

fn ephemeral_cache_control() -> Value {
    json!({"type": "ephemeral"})
}

fn rejected_cache_control(status: u16, body: &Value) -> bool {
    status == 400 && http_error(status, body).to_ascii_lowercase().contains("cache_control")
}

/// A stable session ID for OpenCode Go's routing and prompt cache; one per chat,
/// not per request. Unique per chat on this machine; the gateway only needs an
/// opaque stable string.
fn new_session_id() -> String {
    let n = GO_SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("solidcraft-{t:x}-{n:x}-{:x}", std::process::id())
}

/// Which wire protocol one OpenCode Go model speaks. Go exposes one endpoint per
/// model family (see https://opencode.ai/docs/go/#endpoints); the preset stays a
/// single base URL and each model is routed to its own shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GoProtocol {
    Chat,
    Responses,
    Messages,
    Gemini,
}

/// One Go Chat attempt: a finished reply, or a refusal in the gateway's JSON shape.
enum GoChatOutcome {
    Reply(Reply),
    Refused { status: u16, body: Value },
}

/// The protocol `model` speaks on a Go endpoint, by family (prefix table in
/// match order: `minimax-m3.1-flash` must precede `minimax-`). Anything
/// unknown stays on chat completions; a mismatch at request time falls through
/// to the next protocol (see `should_try_next_go`), so new models keep working.
/// Adding a model is one prefix in the right row.
const GO_PROTOCOL_TABLE: &[(&[&str], GoProtocol)] = &[
    (&["gemini-"], GoProtocol::Gemini),
    (&["grok-", "gpt-", "muse-spark-"], GoProtocol::Responses),
    (&["minimax-m3.1-flash"], GoProtocol::Chat),
    (&["minimax-", "claude-", "qwen"], GoProtocol::Messages),
];

fn go_protocol(model: &str) -> GoProtocol {
    let m = model.trim().to_ascii_lowercase();
    for (prefixes, protocol) in GO_PROTOCOL_TABLE {
        if prefixes.iter().any(|p| m.starts_with(p)) {
            return *protocol;
        }
    }
    GoProtocol::Chat
}

/// The Go gateway root every per-model endpoint hangs under.
const GO_BASE: &str = "https://opencode.ai/inference/go";

/// Most tool calls the loop answers from one reply: every call kept here gets
/// its own `tool` message on the next turn.
const GO_MAX_TOOL_CALLS: usize = 32;

/// The documented Go endpoint for a model's protocol family.
fn go_url(model: &str, protocol: GoProtocol) -> String {
    match protocol {
        GoProtocol::Gemini => {
            let m = model.trim().to_ascii_lowercase();
            format!("{GO_BASE}/google/v1beta/models/{m}:generateContent")
        }
        GoProtocol::Responses => format!("{GO_BASE}/openai/v1/responses"),
        GoProtocol::Messages => format!("{GO_BASE}/anthropic/v1/messages"),
        GoProtocol::Chat => format!("{GO_BASE}/openai/v1/chat/completions"),
    }
}

/// The gateway's refusal wording, lowercased, from either error shape.
fn go_error_detail(body: &Value) -> String {
    body.pointer("/error/message").or_else(|| body.get("error")).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase()
}

/// Whether another Go protocol may succeed after this refusal: the gateway
/// naming a protocol mismatch, or a per-path credential refusal while the same
/// key works on the sibling paths.
fn should_try_next_go(status: u16, body: &Value) -> bool {
    let detail = go_error_detail(body);
    if detail.contains("does not support this protocol") {
        return true;
    }
    if status == 401 {
        return detail.contains("credential");
    }
    false
}

/// Normalize a tool's top-level JSON schema so strict OpenAI-compatible,
/// Anthropic/Messages, and Responses endpoints always see an object schema
/// with a `"properties"` object (for example, when a parameterless plugin or
/// app tool has `{"type": "object"}` without `"properties"`).
fn normalize_tool_schema(schema: Option<&Value>) -> Value {
    let Some(mut obj) = schema.and_then(Value::as_object).cloned() else {
        return json!({"type": "object", "properties": {}});
    };
    if obj.get("type").is_none() {
        obj.insert("type".to_string(), Value::String("object".to_string()));
    }
    if obj.get("type").and_then(Value::as_str) == Some("object") && !obj.get("properties").is_some_and(Value::is_object) {
        obj.insert("properties".to_string(), Value::Object(Map::new()));
    }
    Value::Object(obj)
}

/// The shared `(name, description, params)` of one OpenAI function tool, if it has one.
fn go_fn_parts(t: &Value) -> Option<(&Value, &str, Value)> {
    let f = t.get("function")?;
    let params = normalize_tool_schema(f.get("parameters"));
    Some((f.get("name")?, f.get("description").and_then(Value::as_str).unwrap_or(""), params))
}

/// One tool in an Anthropic/Responses wrapper: `params_key` is `input_schema`
/// (Messages) or `parameters` (Responses, with `"type": "function"`).
fn go_shaped_tool(name: &Value, desc: &str, params: Value, params_key: &str, type_tag: Option<&str>) -> Value {
    let mut m = Map::new();
    if let Some(t) = type_tag {
        m.insert("type".to_string(), Value::String(t.to_string()));
    }
    m.insert("name".to_string(), name.clone());
    m.insert("description".to_string(), Value::String(desc.to_string()));
    m.insert(params_key.to_string(), params);
    Value::Object(m)
}

/// OpenAI function tools as Anthropic tools for Go's Messages endpoints.
fn go_anthropic_tools(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .filter_map(|t| {
            let (name, desc, params) = go_fn_parts(t)?;
            Some(go_shaped_tool(name, desc, params, "input_schema", None))
        })
        .collect()
}

/// OpenAI function tools as Responses API tools.
fn responses_tools(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .filter_map(|t| {
            let (name, desc, params) = go_fn_parts(t)?;
            Some(go_shaped_tool(name, desc, params, "parameters", Some("function")))
        })
        .collect()
}

/// One JSON Schema node reduced to what Gemini's Schema proto accepts: `type`
/// (a single string), `description`, `enum`, `items`, object-only `properties`
/// and string-only `required`. Everything else is dropped because the endpoint
/// rejects unknown names instead of ignoring them.
fn go_gemini_property(schema: &Value) -> Value {
    let Some(o) = schema.as_object() else { return json!({"type": "string"}) };
    let mut out = Map::new();
    let mut kind = Value::String("string".to_string());
    if let Some(t) = o.get("type").and_then(Value::as_str) {
        kind = Value::String(t.to_string());
    }
    out.insert("type".to_string(), kind);
    if let Some(d) = o.get("description").and_then(Value::as_str) {
        out.insert("description".to_string(), Value::String(d.to_string()));
    }
    if let Some(e) = o.get("enum").and_then(Value::as_array) {
        out.insert("enum".to_string(), Value::Array(e.clone()));
    }
    if let Some(items) = o.get("items") {
        out.insert("items".to_string(), go_gemini_property(items));
    }
    if let Some(props) = o.get("properties").and_then(Value::as_object) {
        out.insert("properties".to_string(), Value::Object(props.iter().map(|(k, v)| (k.clone(), go_gemini_property(v))).collect()));
    } else if out.get("type").and_then(Value::as_str) == Some("object") {
        out.insert("properties".to_string(), Value::Object(Map::new()));
    }
    if let Some(req) = o.get("required").and_then(Value::as_array)
        && !req.is_empty()
        && req.iter().all(|r| r.is_string())
    {
        out.insert("required".to_string(), Value::Array(req.clone()));
    }
    Value::Object(out)
}

/// A tool's parameters reduced to a Gemini object schema (see `go_gemini_property`).
fn go_gemini_schema(schema: &Value) -> Value {
    let mut root = go_gemini_property(schema);
    root["type"] = Value::String("object".to_string());
    if root.get("properties").is_none() {
        root["properties"] = Value::Object(Map::new());
    }
    root
}

/// OpenAI function tools as Gemini function declarations.
fn go_gemini_tools(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .filter_map(|t| {
            let (name, desc, params) = go_fn_parts(t)?;
            Some(json!({
                "name": name,
                "description": desc,
                "parameters": go_gemini_schema(&params),
            }))
        })
        .collect()
}

/// Append `item` to the last message with `role` (creating one), so roles keep
/// alternating: Anthropic/Messages merges into `content`, Gemini into `parts`.
/// One turn answers each tool call with its own OpenAI `tool` message here.
fn go_push_item(msgs: &mut Vec<Value>, role: &str, key: &str, item: Value) {
    if let Some(last) = msgs.last_mut() {
        let same = last.get("role").and_then(Value::as_str) == Some(role);
        if same && let Some(items) = last.get_mut(key).and_then(Value::as_array_mut) {
            items.push(item);
            return;
        }
    }
    let mut m = Map::new();
    m.insert("role".to_string(), Value::String(role.to_string()));
    m.insert(key.to_string(), Value::Array(vec![item]));
    msgs.push(Value::Object(m));
}

/// Append `block` to `msgs`, merging into the last message when it already has
/// `role` (Anthropic and Gemini both require alternating roles, and one turn
/// answers each tool call with its own OpenAI `tool` message here).
fn go_push_block(msgs: &mut Vec<Value>, role: &str, block: Value) {
    go_push_item(msgs, role, "content", block);
}

/// A `data:<mime>;base64,<data>` URL as its parts.
fn go_data_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("data:")?;
    let (mime, data) = rest.split_once(";base64,")?;
    if mime.is_empty() || data.is_empty() {
        return None;
    }
    Some((mime, data))
}

/// One OpenAI content part's text, if it has any.
fn openai_part_text(p: &Value) -> Option<&str> {
    p.get("text").and_then(Value::as_str)
}

/// One OpenAI content part's image URL, if it is an image part.
fn openai_part_image_url(p: &Value) -> Option<&str> {
    p.pointer("/image_url/url").and_then(Value::as_str)
}

/// One OpenAI content part's file name and `data:` URL, if it is a file (a PDF).
fn openai_part_file(p: &Value) -> Option<(&str, &str)> {
    Some((p.pointer("/file/filename").and_then(Value::as_str).unwrap_or(""), p.pointer("/file/file_data").and_then(Value::as_str)?))
}

/// One OpenAI tool call's id and function name.
fn openai_tool_call(c: &Value) -> (&str, &str) {
    (c.get("id").and_then(Value::as_str).unwrap_or(""), c.pointer("/function/name").and_then(Value::as_str).unwrap_or(""))
}

/// OpenAI-style history as Anthropic messages; the system note is dropped (the
/// caller sends its own) and tool answers merge so roles alternate.
fn go_anthropic_messages(history: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for m in history {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        match role {
            "user" => match m.get("content") {
                Some(Value::String(t)) => go_push_block(&mut out, "user", json!({"type": "text", "text": t})),
                Some(Value::Array(parts)) => {
                    for p in parts {
                        if let Some(t) = openai_part_text(p) {
                            go_push_block(&mut out, "user", json!({"type": "text", "text": t}));
                        } else if let Some(url) = openai_part_image_url(p)
                            && let Some((mime, data)) = go_data_url(url)
                        {
                            go_push_block(&mut out, "user", json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}}));
                        } else if let Some((name, url)) = openai_part_file(p)
                            && let Some((mime, data)) = go_data_url(url)
                        {
                            go_push_block(&mut out, "user", anthropic_document(name, mime, data));
                        }
                    }
                }
                _ => {}
            },
            "assistant" => {
                if let Some(t) = m.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    go_push_block(&mut out, "assistant", json!({"type": "text", "text": t}));
                }
                if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
                    for c in calls {
                        let (id, name) = openai_tool_call(c);
                        let input = tool_arguments(c.pointer("/function/arguments")).unwrap_or_else(|_| json!({}));
                        go_push_block(&mut out, "assistant", json!({"type": "tool_use", "id": id, "name": name, "input": input}));
                    }
                }
            }
            "tool" => {
                let id = m.get("tool_call_id").and_then(Value::as_str).unwrap_or("");
                let text = m.get("content").and_then(Value::as_str).unwrap_or("");
                let content = if let Some(parts) = m.get("tool_images").and_then(Value::as_array) {
                    let mut blocks = Vec::with_capacity(parts.len() + usize::from(!text.is_empty()));
                    if !text.is_empty() {
                        blocks.push(json!({"type": "text", "text": text}));
                    }
                    for p in parts {
                        if let Some(url) = openai_part_image_url(p)
                            && let Some((mime, data)) = go_data_url(url)
                        {
                            blocks.push(json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}}));
                        } else if let Some(t) = openai_part_text(p).filter(|t| !t.is_empty()) {
                            blocks.push(json!({"type": "text", "text": t}));
                        }
                    }
                    Value::Array(blocks)
                } else {
                    Value::String(text.to_string())
                };
                go_push_block(&mut out, "user", json!({"type": "tool_result", "tool_use_id": id, "content": content}));
            }
            _ => {}
        }
    }
    out
}

/// OpenAI-style history as Responses API input items, with the system note
/// first (no history clone: the note is pushed, not prepended as a message).
/// Assistant history takes `output_text` parts: `input_text` is rejected there.
fn responses_input(system: &str, history: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    out.push(json!({"type": "message", "role": "system", "content": [{"type": "input_text", "text": system}]}));
    for m in history {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        match role {
            "system" => {
                if let Some(t) = m.get("content").and_then(Value::as_str) {
                    out.push(json!({"type": "message", "role": "system", "content": [{"type": "input_text", "text": t}]}));
                }
            }
            "user" => match m.get("content") {
                Some(Value::String(t)) => {
                    out.push(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": t}]}));
                }
                Some(Value::Array(parts)) => {
                    let content: Vec<Value> = parts
                        .iter()
                        .filter_map(|p| {
                            if let Some(t) = openai_part_text(p) {
                                Some(json!({"type": "input_text", "text": t}))
                            } else if let Some((name, url)) = openai_part_file(p) {
                                Some(json!({"type": "input_file", "filename": name, "file_data": url}))
                            } else {
                                openai_part_image_url(p).map(|url| json!({"type": "input_image", "image_url": url}))
                            }
                        })
                        .collect();
                    if !content.is_empty() {
                        out.push(json!({"type": "message", "role": "user", "content": content}));
                    }
                }
                _ => {}
            },
            "assistant" => {
                if let Some(items) = m.get("responses_output").and_then(Value::as_array) {
                    out.extend(items.iter().cloned());
                    continue;
                }
                if let Some(t) = m.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    out.push(json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": t}]}));
                }
                if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
                    for c in calls {
                        let (id, name) = openai_tool_call(c);
                        let args = match c.pointer("/function/arguments") {
                            Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
                            Some(v @ Value::Object(_)) => v.to_string(),
                            _ => "{}".to_string(),
                        };
                        out.push(json!({
                            "type": "function_call",
                            "call_id": id,
                            "name": name,
                            "arguments": args,
                        }));
                    }
                }
            }
            "tool" => {
                let call_id = m.get("tool_call_id").and_then(Value::as_str).unwrap_or("");
                let text = m.get("content").and_then(Value::as_str).unwrap_or("");
                let output = if let Some(parts) = m.get("tool_images").and_then(Value::as_array) {
                    let mut items = Vec::with_capacity(parts.len() + usize::from(!text.is_empty()));
                    if !text.is_empty() {
                        items.push(json!({"type": "input_text", "text": text}));
                    }
                    let mut has_image = false;
                    for p in parts {
                        if let Some(url) = openai_part_image_url(p) {
                            items.push(json!({"type": "input_image", "image_url": url}));
                            has_image = true;
                        } else if let Some(t) = openai_part_text(p).filter(|t| !t.is_empty()) {
                            items.push(json!({"type": "input_text", "text": t}));
                        }
                    }
                    if has_image {
                        Value::Array(items)
                    } else {
                        let joined: Vec<&str> = items.iter().filter_map(|i| i.get("text").and_then(Value::as_str)).collect();
                        Value::String(joined.join("\n"))
                    }
                } else {
                    Value::String(text.to_string())
                };
                out.push(json!({
                    "type": "function_call_output",
                    "call_id": call_id,
                    "output": output,
                }));
            }
            _ => {}
        }
    }
    out
}

/// Tool call ids back to their names, so Gemini answers can name the function
/// they answer (its history items carry only the id).
fn go_call_names(history: &[Value]) -> std::collections::HashMap<String, String> {
    let mut names = std::collections::HashMap::new();
    for m in history {
        if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
            for c in calls {
                if let (Some(id), Some(name)) = (c.get("id").and_then(Value::as_str), c.pointer("/function/name").and_then(Value::as_str)) {
                    names.insert(id.to_string(), name.to_string());
                }
            }
        }
    }
    names
}

fn go_push_part(contents: &mut Vec<Value>, role: &str, part: Value) {
    go_push_item(contents, role, "parts", part);
}

/// OpenAI-style history as Gemini contents (the system note is dropped; the
/// caller sends its own instruction). `sigs` carries the thought signatures of
/// earlier function-call parts, by kept call id: Gemini 3 rejects a tool round
/// whose first function call lacks the signature it sent.
fn go_gemini_contents(history: &[Value], sigs: &std::collections::HashMap<String, String>) -> Vec<Value> {
    // Tool answers name their function via this map; turns without tool
    // results skip the extra history pass entirely (the common case).
    let names = if history.iter().any(|m| m.get("role").and_then(Value::as_str) == Some("tool")) {
        go_call_names(history)
    } else {
        std::collections::HashMap::new()
    };
    let mut out: Vec<Value> = Vec::new();
    let mut pending_images: Vec<Value> = Vec::new();
    let flush_images = |out: &mut Vec<Value>, pending: &mut Vec<Value>| {
        for part in pending.drain(..) {
            go_push_part(out, "user", part);
        }
    };
    for m in history {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        if role != "tool" {
            flush_images(&mut out, &mut pending_images);
        }
        match role {
            "user" => match m.get("content") {
                Some(Value::String(t)) => go_push_part(&mut out, "user", json!({"text": t})),
                Some(Value::Array(parts)) => {
                    for p in parts {
                        if let Some(t) = openai_part_text(p) {
                            go_push_part(&mut out, "user", json!({"text": t}));
                        } else if let Some(url) = openai_part_image_url(p).or_else(|| openai_part_file(p).map(|(_, url)| url))
                            && let Some((mime, data)) = go_data_url(url)
                        {
                            go_push_part(&mut out, "user", json!({"inlineData": {"mimeType": mime, "data": data}}));
                        }
                    }
                }
                _ => {}
            },
            "assistant" => {
                if let Some(t) = m.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    go_push_part(&mut out, "model", json!({"text": t}));
                }
                if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
                    for c in calls {
                        let (id, name) = openai_tool_call(c);
                        let args = tool_arguments(c.pointer("/function/arguments")).unwrap_or_else(|_| json!({}));
                        let call = json!({"name": name, "args": args});
                        go_push_part(
                            &mut out,
                            "model",
                            if let Some(sig) = sigs.get(id) {
                                json!({"functionCall": call, "thoughtSignature": sig})
                            } else {
                                json!({"functionCall": call})
                            },
                        );
                    }
                }
            }
            "tool" => {
                let id = m.get("tool_call_id").and_then(Value::as_str).unwrap_or("");
                let name = names.get(id).map(String::as_str).unwrap_or("tool");
                let base_text = m.get("content").and_then(Value::as_str).unwrap_or("");
                let mut dropped_notes: Vec<&str> = Vec::new();
                if let Some(parts) = m.get("tool_images").and_then(Value::as_array) {
                    for p in parts {
                        if let Some(url) = openai_part_image_url(p)
                            && let Some((mime, data)) = go_data_url(url)
                        {
                            pending_images.push(json!({"inlineData": {"mimeType": mime, "data": data}}));
                        } else if let Some(t) = openai_part_text(p).filter(|t| !t.is_empty()) {
                            dropped_notes.push(t);
                        }
                    }
                }
                let text = if dropped_notes.is_empty() {
                    base_text.to_string()
                } else {
                    let mut lines = Vec::with_capacity(dropped_notes.len() + usize::from(!base_text.is_empty()));
                    if !base_text.is_empty() {
                        lines.push(base_text);
                    }
                    lines.extend(dropped_notes);
                    lines.join("\n")
                };
                go_push_part(&mut out, "user", json!({"functionResponse": {"name": name, "response": {"output": text}}}));
            }
            _ => {}
        }
    }
    flush_images(&mut out, &mut pending_images);
    out
}

/// OpenAI Chat Completions `messages` from the system note and OpenAI-shaped history.
/// Strips internal `tool_images` fields from `role: "tool"` messages (keeping string `content`
/// for providers that reject array content on tool messages) and appends one `role: "user"`
/// message with `image_url` data URI blocks immediately after each contiguous run of `tool`
/// messages that carried active images.
fn openai_chat_messages(system: &str, history: &[Value]) -> Vec<Value> {
    let mut messages = Vec::with_capacity(history.len() + 1);
    messages.push(json!({"role": "system", "content": system}));
    let mut pending_images: Vec<Value> = Vec::new();
    let flush_images = |messages: &mut Vec<Value>, pending: &mut Vec<Value>| {
        if !pending.is_empty() {
            let mut content = Vec::with_capacity(pending.len() + 1);
            content.push(json!({"type": "text", "text": TOOL_IMAGES_NOTE}));
            content.append(pending);
            messages.push(json!({"role": "user", "content": content}));
        }
    };
    for m in history {
        if m.get("role").and_then(Value::as_str) != Some("tool") {
            flush_images(&mut messages, &mut pending_images);
            messages.push(m.clone());
            continue;
        }
        let Some(parts) = m.get("tool_images").and_then(Value::as_array) else {
            messages.push(m.clone());
            continue;
        };
        let mut active = 0usize;
        let mut dropped_notes: Vec<&str> = Vec::new();
        for p in parts {
            if openai_part_image_url(p).is_some() {
                pending_images.push(p.clone());
                active += 1;
            } else if let Some(t) = openai_part_text(p).filter(|t| !t.is_empty()) {
                dropped_notes.push(t);
            }
        }
        let base_text = m.get("content").and_then(Value::as_str).unwrap_or("");
        let wire_text = if !dropped_notes.is_empty() {
            let mut lines = Vec::with_capacity(dropped_notes.len() + usize::from(!base_text.is_empty()));
            if !base_text.is_empty() {
                lines.push(base_text);
            }
            lines.extend(dropped_notes);
            lines.join("\n")
        } else if base_text.is_empty() && active > 0 {
            TOOL_IMAGE_FALLBACK_TEXT.to_string()
        } else {
            base_text.to_string()
        };
        let mut clean = m.as_object().cloned().unwrap_or_default();
        clean.remove("tool_images");
        clean.insert("content".to_string(), Value::String(wire_text));
        messages.push(Value::Object(clean));
    }
    flush_images(&mut messages, &mut pending_images);
    messages
}

/// The tool loop's Reply from shown text and tool calls; the kept assistant
/// message stays OpenAI-shaped so the loop stores one history shape for Go.
fn go_reply_from_parts(text: Vec<(bool, String)>, calls: Vec<Call>, kept_calls: Vec<Value>, usage: Option<Usage>) -> Reply {
    let joined: String = text.iter().map(|(_, t)| t.as_str()).collect();
    let mut assistant = json!({"role": "assistant", "content": if joined.is_empty() { Value::Null } else { Value::String(joined) }});
    if !kept_calls.is_empty() {
        assistant["tool_calls"] = Value::Array(kept_calls);
    }
    Reply { text, calls, assistant, stop: "", streamed: false, usage }
}

/// Shared text + capped tool-call accumulator for the three Go reply parsers.
/// The kept assistant message stays OpenAI-shaped: one history shape for all Go.
#[derive(Default)]
struct GoCallAccum {
    text: Vec<(bool, String)>,
    calls: Vec<Call>,
    kept_calls: Vec<Value>,
}

impl GoCallAccum {
    fn push_text(&mut self, text: &str) {
        self.text.push((false, text.to_string()));
    }

    fn full(&self) -> bool {
        self.calls.len() >= GO_MAX_TOOL_CALLS
    }

    fn push_call(&mut self, id: String, name: String, arguments: Result<Value, String>, raw_args: String) {
        self.calls.push(Call { id: id.clone(), name: name.clone(), arguments: arguments.clone() });
        self.kept_calls.push(json!({"id": id, "type": "function", "function": {"name": name, "arguments": raw_args}}));
    }

    fn into_reply(self, usage: Option<Usage>) -> Reply {
        go_reply_from_parts(self.text, self.calls, self.kept_calls, usage)
    }
}

/// A Responses API answer as the tool loop's Reply; the kept assistant message
/// is OpenAI-shaped so the loop stores one history shape for all of Go.
fn go_responses_reply(body: &Value) -> Reply {
    let mut acc = GoCallAccum::default();
    if let Some(items) = body.get("output").and_then(Value::as_array) {
        for item in items {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(parts) = item.get("content").and_then(Value::as_array) {
                        // One text entry per message, as on the Chat path: parts of a
                        // single answer join instead of emitting one event each.
                        let joined: String = parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect();
                        if !joined.is_empty() {
                            acc.push_text(&joined);
                        }
                    }
                }
                Some("function_call") if !acc.full() => {
                    let id = item.get("call_id").and_then(Value::as_str).map_or_else(|| format!("call-{}", acc.calls.len()), str::to_string);
                    let name = item.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                    let raw_args = match item.get("arguments") {
                        Some(Value::String(s)) => s.clone(),
                        Some(v) => v.to_string(),
                        None => "{}".to_string(),
                    };
                    let arguments = tool_arguments(item.get("arguments"));
                    acc.push_call(id, name, arguments, raw_args);
                }
                _ => {}
            }
        }
    }
    acc.into_reply(body_usage(body))
}

fn responses_url(base: &str) -> String {
    format!("{}/responses", base.trim_end_matches('/'))
}

fn responses_body(model: &str, input: Value, effort: Option<&str>) -> Value {
    let mut body = json!({"model": model, "input": input, "store": false, "include": ["reasoning.encrypted_content"]});
    if let Some(effort) = effort {
        body["reasoning"] = json!({"effort": effort});
    }
    body
}

/// Retain native output items in their original order for the next stateless request.
fn responses_reply(body: &Value) -> Result<Reply, String> {
    let invalid = || tr!("ui.ai_invalid_responses_reply").to_string();
    let complete = match body.get("status").and_then(Value::as_str) {
        Some("completed") => true,
        Some("incomplete") => false,
        Some("failed") => return Err(http_error(200, body)),
        _ => return Err(invalid()),
    };
    let mut stop = if complete {
        ""
    } else {
        match body.pointer("/incomplete_details/reason").and_then(Value::as_str) {
            Some("max_output_tokens") => "max_tokens",
            reason => stop_reason(reason),
        }
    };
    let items = body.get("output").and_then(Value::as_array).ok_or_else(invalid)?;
    // After a cutoff, replay the reasoning before the last retained message. Trailing reasoning
    // may belong to a tool call that was cut off.
    let reasoning_end = if complete { items.len() } else { items.iter().rposition(|item| item["type"] == "message").unwrap_or(0) };
    let mut text = Vec::new();
    let mut calls: Vec<Call> = Vec::new();
    let mut kept = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match item.get("type").and_then(Value::as_str) {
            Some("message") => {
                if let Some(parts) = item.get("content").and_then(Value::as_array) {
                    for part in parts {
                        let field = match part.get("type").and_then(Value::as_str) {
                            Some("output_text") => "text",
                            Some("refusal") => {
                                stop = "refusal";
                                "refusal"
                            }
                            _ => continue,
                        };
                        if let Some(t) = part.get(field).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                            text.push((false, t.to_string()));
                        }
                    }
                }
                kept.push(item.clone());
            }
            Some("reasoning") if index < reasoning_end => kept.push(item.clone()),
            Some("function_call") if complete && calls.len() < 32 => {
                let id = item.get("call_id").and_then(Value::as_str).filter(|id| !id.is_empty()).ok_or_else(invalid)?;
                let name = item.get("name").and_then(Value::as_str).filter(|name| !name.is_empty()).ok_or_else(invalid)?;
                if calls.iter().any(|call| call.id == id) {
                    return Err(invalid());
                }
                calls.push(Call { id: id.to_string(), name: name.to_string(), arguments: tool_arguments(item.get("arguments")) });
                kept.push(item.clone());
            }
            _ => {}
        }
    }
    if stop == "refusal" {
        calls.clear();
        kept.retain(|item| item["type"] != "function_call");
    }
    Ok(Reply { text, calls, assistant: json!({"role": "assistant", "responses_output": kept}), stop, streamed: false, usage: body_usage(body) })
}

/// An Anthropic messages answer as the tool loop's Reply (history stays OpenAI-shaped).
fn go_messages_reply(body: &Value) -> Reply {
    let mut acc = GoCallAccum::default();
    if let Some(blocks) = body.get("content").and_then(Value::as_array) {
        for b in blocks {
            match b.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(t) = b.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                        acc.push_text(t);
                    }
                }
                Some("tool_use") if !acc.full() => {
                    let id = b.get("id").and_then(Value::as_str).map_or_else(|| format!("toolu-{}", acc.calls.len()), str::to_string);
                    let name = b.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                    let raw_args = b.get("input").map(|i| i.to_string()).unwrap_or_else(|| "{}".to_string());
                    let arguments = tool_arguments(b.get("input"));
                    acc.push_call(id, name, arguments, raw_args);
                }
                _ => {}
            }
        }
    }
    acc.into_reply(body_usage(body))
}

/// A Gemini answer as the tool loop's Reply (history stays OpenAI-shaped).
fn go_gemini_reply(body: &Value) -> Reply {
    let mut acc = GoCallAccum::default();
    if let Some(parts) = body.pointer("/candidates/0/content/parts").and_then(Value::as_array) {
        for p in parts.iter() {
            if let Some(t) = p.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                acc.push_text(t);
            } else if let Some(call) = p.get("functionCall") {
                if acc.full() {
                    continue;
                }
                let name = call.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let raw_args = call.get("args").map(|a| a.to_string()).unwrap_or_else(|| "{}".to_string());
                let arguments = tool_arguments(call.get("args"));
                // Unique across rounds: `go_call_names` maps the whole history, so a
                // repeated `call-0` would answer an old result with the newest name.
                let id = format!("go-{}", GO_GEMINI_CALL_COUNTER.fetch_add(1, Ordering::Relaxed));
                acc.push_call(id, name, arguments, raw_args);
            }
        }
    }
    acc.into_reply(body_usage(body))
}

/// A Gemini answer's thought signatures, in function-call part order, to replay
/// on the next request (Gemini 3 requires them for tool rounds).
fn go_gemini_signatures(body: &Value) -> Vec<Option<String>> {
    body.pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter(|p| p.get("functionCall").is_some())
                .map(|p| p.get("thoughtSignature").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub struct ApiConfig {
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    pub model: String,
    pub key: Option<String>,
    pub allow_insecure_http: bool,
    pub http: HttpFn,
    /// Optional streaming HTTP transport (SSE); when `None`, falls back to non-streaming `http`.
    pub http_stream: Option<HttpStreamFn>,
    /// How long one model request may take, in seconds (the endpoint's setting).
    pub request_timeout_s: u64,
    /// The reasoning effort to send as `reasoning_effort`; empty sends nothing and the
    /// provider's own default applies. A set value wins over the `none` retry (#3817): that
    /// retry only runs when no effort was chosen.
    pub reasoning_effort: String,
    pub openai_responses: bool,
}

enum Cmd {
    Prompt(Vec<PromptPart>),
    NewChat,
    SetModel(String),
    SetRequestTimeout(u64),
    SetReasoningEffort(String),
    SetServiceTier(ServiceTier),
    SetInstructions(String),
}

type LeftBehind = Arc<std::sync::Mutex<std::collections::BTreeSet<u64>>>;

pub struct ApiBackend {
    cmds: Option<Sender<Cmd>>,
    events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    calls: Arc<AtomicU64>,
    left_behind: LeftBehind,
    live_note: Arc<std::sync::Mutex<Option<String>>>,
    mcp: Option<ProcessHandle>,
}

impl ApiBackend {
    pub fn start(cfg: ApiConfig, ctx: StartContext) -> Result<ApiBackend, String> {
        if cfg.key.is_some() && !super::agents::key_allowed_for(&cfg.base_url, cfg.protocol == Protocol::OpenAi && cfg.allow_insecure_http) {
            return Err(tr!("ui.ai_key_needs_https").to_string());
        }
        // One stable session ID per chat for OpenCode Go's routing and prompt cache.
        let session_id = new_session_id();
        // The same MCP server an ACP agent would get.
        let mcp = match &ctx.bridge {
            Some(b) => {
                let argv: Vec<String> = std::iter::once(b.cli.to_string_lossy().into_owned()).chain(b.mcp_args()).collect();
                Some(AgentProcess::spawn(&argv, &ctx.cwd, &["SOLIDCRAFT_CONTROL_TOKEN"], || {})?)
            }
            None => None,
        };
        let handle = mcp.as_ref().map(AgentProcess::handle);
        let calls = Arc::new(AtomicU64::new(0));
        let worker_calls = calls.clone();
        let left_behind = LeftBehind::default();
        let worker_left_behind = left_behind.clone();
        let (cmd_tx, cmd_rx) = channel::<Cmd>();
        let (ev_tx, events) = channel::<Event>();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let live_note = Arc::new(std::sync::Mutex::new(None));
        let worker_live_note = live_note.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::from(ctx.wake);
        let conversation = crate::worker::spawn("agent conversation", move || {
            let mut w = Worker {
                cfg,
                mcp,
                next: 0,
                tools: Vec::new(),
                tool_names: Vec::new(),
                history: Vec::new(),
                note: super::acp::SYSTEM_NOTE.to_string(),
                live_note: worker_live_note,
                session_id,
                gemini_sigs: Default::default(),
                events: ev_tx,
                wake,
                cancel: stop,
                calls: worker_calls,
                left_behind: worker_left_behind,
                no_reasoning: Default::default(),
                no_stream_options: Default::default(),
                no_cache_control: Default::default(),
                service_tier: ServiceTier::Default,
            };
            w.run(cmd_rx);
        });
        // No thread for the conversation (#26214): the start fails with the system's reason. The
        // refused work is dropped with the MCP server it was given, which ends that server.
        conversation.map_err(|e| e.to_string())?;
        Ok(ApiBackend { cmds: Some(cmd_tx), events, cancel, calls, left_behind, live_note, mcp: handle })
    }
}

impl ChatBackend for ApiBackend {
    fn poll(&mut self) -> Vec<Event> {
        self.events.try_iter().take(512).collect()
    }
    fn prompt(&mut self, parts: &[PromptPart]) {
        self.cancel.store(false, Ordering::Relaxed);
        if let Some(c) = &self.cmds {
            let _ = c.send(Cmd::Prompt(parts.to_vec()));
        }
    }
    fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    fn set_model(&mut self, model: &str) {
        if let Some(c) = &self.cmds {
            let _ = c.send(Cmd::SetModel(model.to_string()));
        }
    }
    fn set_request_timeout(&mut self, secs: u64) {
        if let Some(c) = &self.cmds {
            let _ = c.send(Cmd::SetRequestTimeout(secs));
        }
    }
    fn set_reasoning_effort(&mut self, effort: &str) {
        if let Some(c) = &self.cmds {
            let _ = c.send(Cmd::SetReasoningEffort(effort.to_string()));
        }
    }
    fn set_service_tier(&mut self, tier: ServiceTier) {
        if let Some(c) = &self.cmds {
            let _ = c.send(Cmd::SetServiceTier(tier));
        }
    }
    fn set_instructions(&mut self, text: &str) {
        if let Ok(mut slot) = self.live_note.lock() {
            *slot = Some(super::acp::system_note(text));
        }
        if let Some(c) = &self.cmds {
            let _ = c.send(Cmd::SetInstructions(text.to_string()));
        }
    }
    fn new_session(&mut self) {
        // A running turn is cancelled; the worker resets the history once it has ended.
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(c) = &self.cmds {
            let _ = c.send(Cmd::NewChat);
        }
    }
    fn answer_permission(&mut self, _key: u64, _option: Option<&str>) {}
    fn authenticate(&mut self, _method: &str) {}
    fn tool_call(&self) -> Option<u64> {
        Some(self.calls.load(Ordering::SeqCst))
    }
    fn call_left_behind(&self, call: u64) -> bool {
        self.left_behind.lock().unwrap_or_else(|e| e.into_inner()).contains(&call)
    }
    fn pid(&self) -> Option<u32> {
        self.mcp.as_ref().and_then(ProcessHandle::pid)
    }
    fn shutdown(&mut self, wait: bool) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cmds = None;
        if let Some(h) = self.mcp.take() {
            h.shutdown(wait);
        }
    }

    fn shutdown_async(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.cancel.store(true, Ordering::Relaxed);
        self.cmds = None;
        self.mcp.take().and_then(|h| h.shutdown_async())
    }
}

impl Drop for ApiBackend {
    fn drop(&mut self) {
        self.shutdown(false);
    }
}

struct Worker {
    cfg: ApiConfig,
    mcp: Option<AgentProcess>,
    next: u64,
    /// The MCP tools in the endpoint's own shape (function tools, or `input_schema` tools).
    tools: Vec<Value>,
    /// The tools' names, whichever shape `tools` has.
    tool_names: Vec<String>,
    /// The conversation in the endpoint's shape, without the system note (sent separately).
    history: Vec<Value>,
    /// The system note every request carries ([`super::acp::system_note`]).
    note: String,
    /// Pending system-note edit applied immediately between turns and between tool rounds (#30782).
    live_note: Arc<std::sync::Mutex<Option<String>>>,
    /// OpenCode Go's stable session ID for this chat (one per chat, not per request).
    session_id: String,
    /// Thought signatures of Gemini function-call parts, by kept call id, for the
    /// next tool request. Stays outside the history so other protocols never see it.
    gemini_sigs: std::cell::RefCell<std::collections::HashMap<String, String>>,
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    cancel: Arc<AtomicBool>,
    /// The tool calls sent so far ([`ChatBackend::tool_call`]).
    calls: Arc<AtomicU64>,
    /// The calls given up on ([`ChatBackend::call_left_behind`]).
    left_behind: LeftBehind,
    /// Set once the endpoint refused tools together with a reasoning effort: later requests ask for none.
    no_reasoning: std::cell::Cell<bool>,
    /// Set once an OpenAI-compatible endpoint refused `stream_options`: later requests omit it.
    no_stream_options: std::cell::Cell<bool>,
    /// Set once an endpoint refused `cache_control`: later requests omit it.
    no_cache_control: std::cell::Cell<bool>,
    service_tier: ServiceTier,
}

impl Worker {
    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
        (self.wake)();
    }

    fn run(&mut self, cmds: Receiver<Cmd>) {
        if let Err(e) = self.start_mcp() {
            self.emit(Event::Error(e));
        }
        self.emit(Event::ToolsAvailable(!self.tools.is_empty()));
        // PDFs go as documents, which the model reads with their drawings.
        self.emit(Event::Documents(true));
        self.emit(Event::Ready { agent: format!("{} · {}", self.cfg.name, self.cfg.model), images: true });
        // The endpoint's models for the picker. An endpoint that does not list them still shows the
        // configured model, and says why there are no others.
        let configured = ModelInfo { id: self.cfg.model.clone(), name: self.cfg.model.clone(), description: String::new() };
        let available = match self.model_list() {
            Ok(mut list) => {
                self.emit(Event::ModelsNote(None));
                if !self.cfg.model.is_empty() && !list.iter().any(|m| m.id == self.cfg.model) {
                    list.insert(0, configured);
                }
                list
            }
            Err(e) => {
                self.emit(Event::ModelsNote(Some(e)));
                if self.cfg.model.is_empty() { Vec::new() } else { vec![configured] }
            }
        };
        if !available.is_empty() {
            self.emit(Event::Models { current: self.cfg.model.clone(), available });
        }
        for cmd in cmds {
            match cmd {
                Cmd::Prompt(parts) => self.turn(parts),
                Cmd::SetModel(m) => {
                    self.cfg.model = m;
                    self.no_cache_control.set(false);
                }
                Cmd::SetRequestTimeout(secs) => self.cfg.request_timeout_s = secs,
                Cmd::SetReasoningEffort(effort) => {
                    self.cfg.reasoning_effort = super::agents::reasoning_effort(&effort);
                    // A new choice starts the refusal dance again: an earlier `none` answer was
                    // the endpoint's, not the user's, and must not silently override the choice.
                    self.no_reasoning.set(false);
                }
                Cmd::SetServiceTier(tier) => {
                    if tier == ServiceTier::Default || self.cfg.protocol.service_tiers(&self.cfg.base_url, self.cfg.openai_responses).contains(&tier)
                    {
                        self.service_tier = tier;
                    }
                }
                Cmd::SetInstructions(text) => {
                    self.note = super::acp::system_note(&text);
                    if let Ok(mut slot) = self.live_note.lock() {
                        *slot = None;
                    }
                }
                Cmd::NewChat => {
                    self.history.clear();
                    // A new conversation gets a fresh Go session ID for routing and caching.
                    self.session_id = new_session_id();
                    self.gemini_sigs.borrow_mut().clear();
                    self.cancel.store(false, Ordering::Relaxed);
                    self.emit(Event::Ready { agent: format!("{} · {}", self.cfg.name, self.cfg.model), images: true });
                }
            }
        }
        if let Some(mut m) = self.mcp.take() {
            m.shutdown(false);
        }
    }

    /// The endpoint's models, in the shape its protocol lists them.
    fn model_list(&self) -> Result<Vec<ModelInfo>, String> {
        match self.cfg.protocol {
            Protocol::OpenAi => model_list(&self.cfg.http, &self.cfg.base_url, self.cfg.key.as_deref(), self.cfg.allow_insecure_http),
            Protocol::Anthropic => anthropic_model_list(&self.cfg.http, &self.cfg.base_url, self.cfg.key.as_deref()),
        }
    }

    /// One MCP request to the server; its `result`.
    fn mcp_call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.mcp_call_within(method, params, TOOL_TIMEOUT, STOP_TIMEOUT)
    }

    /// [`Worker::mcp_call`] answered within `limit`. A tool call given up on, by Stop or by the
    /// limit, is cancelled in the server too, which would otherwise run it to its end (#39579);
    /// what it answers within `stop_limit` (its steps undone, or done after all) is the result.
    fn mcp_call_within(&mut self, method: &str, params: Value, limit: Duration, stop_limit: Duration) -> Result<Value, String> {
        let Some(m) = self.mcp.as_ref() else { return Err("no SolidCraft tools in this session".into()) };
        self.next += 1;
        let id = self.next;
        if method == "tools/call" {
            // Before the call goes out: what it asks of the app comes later.
            self.calls.fetch_add(1, Ordering::SeqCst);
        }
        m.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut deadline = std::time::Instant::now() + limit;
        let mut given_up = None;
        loop {
            // Wait in short slices so Stop and Send now are seen at once.
            let why = if given_up.is_none() && self.cancel.load(Ordering::Relaxed) {
                Some(CANCELLED)
            } else if std::time::Instant::now() >= deadline {
                Some("the SolidCraft tools did not answer")
            } else {
                None
            };
            if let Some(why) = why {
                // Its late answer is skipped later (its id no longer matches).
                if given_up.is_some() || method != "tools/call" {
                    if given_up.is_some() {
                        self.left_behind.lock().unwrap_or_else(|e| e.into_inner()).insert(self.calls.load(Ordering::SeqCst));
                    }
                    return Err(given_up.unwrap_or(why).into());
                }
                m.send(&json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id, "reason": why}}));
                given_up = Some(why);
                deadline = std::time::Instant::now() + stop_limit;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now()).min(CANCEL_POLL);
            match m.from_agent.recv_timeout(left) {
                Ok(FromAgent::Line(l)) => {
                    let Ok(v) = serde_json::from_str::<Value>(l.trim()) else { continue };
                    if v.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some(e) = v.get("error") {
                        return Err(e.get("message").and_then(Value::as_str).unwrap_or("error").to_string());
                    }
                    return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                }
                Ok(FromAgent::Exited(_)) => return Err("the SolidCraft tools stopped".into()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err("the SolidCraft tools did not answer".into()),
            }
        }
    }

    fn start_mcp(&mut self) -> Result<(), String> {
        if self.mcp.is_none() {
            return Ok(());
        }
        self.mcp_call(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "solidcraft-agent-chat", "version": env!("CARGO_PKG_VERSION")}}),
        )?;
        if let Some(m) = &self.mcp {
            m.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        }
        self.refresh_tools()
    }

    /// Lists the tools again, so a plugin installed, enabled or removed since the last turn is
    /// offered (or no longer offered) from the next turn on. Both lists change together.
    fn refresh_tools(&mut self) -> Result<(), String> {
        if self.mcp.is_none() {
            return Ok(());
        }
        let list = self.mcp_call("tools/list", json!({}))?;
        self.tools = match self.cfg.protocol {
            Protocol::OpenAi => openai_tools(&list),
            Protocol::Anthropic => anthropic_tools(&list),
        };
        self.tool_names = tool_names(&list);
        Ok(())
    }

    fn turn(&mut self, parts: Vec<PromptPart>) {
        // A failed refresh keeps the previous listing: the turn still runs with the tools it had.
        let _ = self.refresh_tools();
        self.history.push(user_message(self.cfg.protocol, &parts));
        let mut dropped = drop_old_views(&mut self.history, MAX_HISTORY_IMAGES);
        // The whole request has to fit: older pictures and PDFs go first, one kind-pair at a time.
        let mut keep = MAX_HISTORY_IMAGES;
        while keep > 0 && media_bytes(&self.history) > MAX_REQUEST_MEDIA {
            keep -= 1;
            dropped |= drop_old_views(&mut self.history, keep);
        }
        let trimmed = self.trim_history();
        if (dropped || trimmed) && self.cfg.protocol == Protocol::Anthropic {
            drop_thinking(&mut self.history);
        }
        // What is left over the limit is this message's own: it isn't sent, and nothing of it is
        // dropped without the user knowing.
        let media = media_bytes(&self.history);
        if media > MAX_REQUEST_MEDIA {
            self.history.pop();
            let mb = |b: usize| format!("{:.1}", (b / 4 * 3) as f64 / (1024.0 * 1024.0));
            let max = ((MAX_REQUEST_MEDIA / 4 * 3) / (1024 * 1024)).to_string();
            self.emit(Event::Error(tr!("ui.ai_request_too_big", size = &mb(media), max = &max)));
            self.emit(Event::TurnEnded { reason: "error".into() });
            return;
        }
        let carries_media = self.history.last().is_some_and(|m| media_bytes(std::slice::from_ref(m)) > 0);
        let mut first = true;
        // No cap on requests: Stop sets `cancel`, checked at the top of every round.
        loop {
            // The history as of here is complete (every tool call answered): a cancelled request
            // goes back to it, so no half-finished round is left to confuse the next message.
            let sound = self.history.len();
            if self.cancel.load(Ordering::Relaxed) {
                self.emit(Event::TurnEnded { reason: "cancelled".into() });
                return;
            }
            if let Ok(mut slot) = self.live_note.lock()
                && let Some(note) = slot.take()
            {
                self.note = note;
            }
            let reply = match self.request() {
                Ok(_) if self.cancel.load(Ordering::Relaxed) => {
                    self.history.truncate(sound);
                    self.emit(Event::TurnEnded { reason: "cancelled".into() });
                    return;
                }
                Ok(r) => r,
                Err(_) if self.cancel.load(Ordering::Relaxed) => {
                    self.history.truncate(sound);
                    self.emit(Event::TurnEnded { reason: "cancelled".into() });
                    return;
                }
                // The conversation no longer fits the model's context window (#21294): the oldest
                // turn goes and the request is asked again, until only this message is left.
                Err(e) if context_full(&e) => {
                    let removed = drop_oldest_turn(&mut self.history);
                    if removed == 0 {
                        self.emit(Event::Error(format!("{e}\n{}", tr!("ui.agent_chat_context_full_new_chat"))));
                        self.emit(Event::TurnEnded { reason: "error".into() });
                        return;
                    }
                    if self.cfg.protocol == Protocol::Anthropic {
                        drop_finished_thinking(&mut self.history);
                    }
                    self.emit(Event::Text { thought: true, text: tr!("ui.agent_chat_context_trimmed").to_owned() });
                    continue;
                }
                // Refused before any reply: a message with pictures or PDFs is taken back out, so
                // the next message doesn't send a file the endpoint won't take again. After a reply
                // or a tool call the history stays: those happened.
                Err(e) if first && carries_media => {
                    self.history.truncate(sound.saturating_sub(1));
                    self.emit(Event::Error(format!("{e} ({})", tr!("ui.ai_media_message_dropped"))));
                    self.emit(Event::TurnEnded { reason: "error".into() });
                    return;
                }
                Err(e) => {
                    self.emit(Event::Error(e));
                    self.emit(Event::TurnEnded { reason: "error".into() });
                    return;
                }
            };
            first = false;
            if !reply.streamed {
                for (thought, text) in reply.text {
                    self.emit(Event::Text { thought, text });
                }
            }
            if let Some(usage) = reply.usage {
                self.emit(Event::Usage(usage));
            }
            self.history.push(reply.assistant);
            if reply.calls.is_empty() {
                self.emit(Event::TurnEnded { reason: reply.stop.into() });
                return;
            }
            // Anthropic takes every result of a round in one user message; OpenAI takes one
            // `tool` message per call.
            let mut results = Vec::new();
            for c in reply.calls.iter().take(32) {
                let args = c.arguments.clone().unwrap_or_else(|_| json!({}));
                let title = tool_title(&c.name, &args);
                let tool_id = format!("{}-{}", c.id, self.next);
                self.emit(Event::Tool {
                    id: tool_id.clone(),
                    title: Some(title),
                    kind: Some(String::new()),
                    status: Some(ToolStatus::InProgress),
                    input: c.arguments.as_ref().ok().filter(|a| a.is_object()).cloned(),
                    output: None,
                });
                let output = if self.cancel.load(Ordering::Relaxed) {
                    ToolOutput::plain(CANCELLED.to_string(), true)
                } else if let Err(e) = &c.arguments {
                    // A call whose arguments do not parse is answered, never run with `{}`.
                    ToolOutput::plain(format!("Not run: {e}"), true)
                } else if !self.tool_names.iter().any(|n| n == &c.name) {
                    ToolOutput::plain(format!("unknown tool `{}`", c.name), true)
                } else {
                    // A plugin tool goes back by its MCP name, and through the same approval
                    // gate as every other call: the app asks before it runs.
                    match self.mcp_call("tools/call", json!({"name": mcp_tool_name(&c.name), "arguments": args})) {
                        Ok(r) => extract_tool_output(&r),
                        Err(e) => ToolOutput::plain(e, true),
                    }
                };
                let shown = output.display_text();
                self.emit(Event::Tool {
                    id: tool_id,
                    title: None,
                    kind: None,
                    status: Some(if output.failed { ToolStatus::Failed } else { ToolStatus::Completed }),
                    input: None,
                    output: Some(shown),
                });
                match self.cfg.protocol {
                    Protocol::OpenAi => self.history.push(openai_tool_message(&c.id, &output)),
                    Protocol::Anthropic => results.push(anthropic_tool_result(&c.id, &output)),
                }
            }
            if self.cfg.protocol == Protocol::Anthropic && !results.is_empty() {
                self.history.push(json!({"role": "user", "content": results}));
            }
            if drop_old_views(&mut self.history, MAX_HISTORY_IMAGES) && self.cfg.protocol == Protocol::Anthropic {
                drop_finished_thinking(&mut self.history);
            }
        }
    }

    /// Keep the conversation bounded and starting at a user message, so neither protocol sees a
    /// reply or a tool result without the message it answers. True when a message was removed.
    fn trim_history(&mut self) -> bool {
        let before = self.history.len();
        while self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
        while self.history.first().is_some_and(|m| !starts_a_turn(m)) {
            self.history.remove(0);
        }
        self.history.len() != before
    }

    /// The reasoning effort the user chose for this endpoint, or `None` to send nothing and let
    /// the provider apply its own default.
    fn reasoning_effort(&self) -> Option<&str> {
        (!self.cfg.reasoning_effort.trim().is_empty()).then(|| self.cfg.reasoning_effort.trim())
    }

    fn request(&self) -> Result<Reply, String> {
        // OpenCode Go serves one protocol per model family behind a single base URL.
        if self.cfg.protocol == Protocol::OpenAi && super::agents::is_opencode_go(&self.cfg.base_url) {
            return self.go_request();
        }
        if let Some(stream) = &self.cfg.http_stream {
            return self.request_stream(stream);
        }
        let responses = self.uses_responses();
        let mut body = if responses { self.responses_body() } else { self.body() };
        self.add_service_tier(&mut body);
        let (mut status, mut v) = self.post(&body)?;
        if responses {
            return if status == 200 { responses_reply(&v) } else { Err(http_error(status, &v)) };
        }
        if !self.no_cache_control.get() && body.get("cache_control").is_some() && rejected_cache_control(status, &v) {
            self.no_cache_control.set(true);
            if let Some(obj) = body.as_object_mut() {
                obj.remove("cache_control");
            }
            (status, v) = self.post(&body)?;
        }
        // Some OpenAI models refuse function tools on this endpoint unless the reasoning effort is
        // "none" (HTTP 400 naming `reasoning_effort`): ask again once with it, and keep it for the
        // next requests. Anthropic has no such parameter. A reasoning effort the user chose wins:
        // the refusal is shown instead of being replaced silently (#10241).
        let refused = self.cfg.protocol == Protocol::OpenAi
            && status == 400
            && !self.tools.is_empty()
            && !self.no_reasoning.get()
            && self.reasoning_effort().is_none()
            && http_error(status, &v).contains("reasoning_effort");
        if refused {
            self.no_reasoning.set(true);
            body["reasoning_effort"] = json!("none");
            let (status, v) = self.post(&body)?;
            return if status == 200 { Ok(reply(self.cfg.protocol, &v)) } else { Err(http_error(status, &v)) };
        }
        if status != 200 {
            return Err(http_error(status, &v));
        }
        Ok(reply(self.cfg.protocol, &v))
    }

    /// The service tier the user picked, when it is not the endpoint's default.
    fn add_service_tier(&self, body: &mut Value) {
        if self.service_tier != ServiceTier::Default {
            body["service_tier"] = json!(self.service_tier.id());
        }
    }

    fn request_stream(&self, stream: &HttpStreamFn) -> Result<Reply, String> {
        if self.uses_responses() {
            let mut body = self.responses_body();
            self.add_service_tier(&mut body);
            body["stream"] = json!(true);
            return match self.post_stream(stream, StreamKind::Responses, &body)? {
                StreamOutcome::Streamed(r) => r,
                StreamOutcome::Json(200, v) => responses_reply(&v),
                StreamOutcome::Json(status, v) => Err(http_error(status, &v)),
            };
        }
        let kind = match self.cfg.protocol {
            Protocol::OpenAi => StreamKind::OpenAiChat,
            Protocol::Anthropic => StreamKind::Anthropic,
        };
        let mut body = self.body();
        self.add_service_tier(&mut body);
        body["stream"] = json!(true);
        if kind == StreamKind::OpenAiChat && !self.no_stream_options.get() {
            body["stream_options"] = json!({"include_usage": true});
        }
        let (mut status, mut v) = match self.post_stream(stream, kind, &body)? {
            StreamOutcome::Streamed(r) => return r,
            StreamOutcome::Json(status, v) => (status, v),
        };
        if !self.no_cache_control.get() && body.get("cache_control").is_some() && rejected_cache_control(status, &v) {
            self.no_cache_control.set(true);
            if let Some(obj) = body.as_object_mut() {
                obj.remove("cache_control");
            }
            match self.post_stream(stream, kind, &body)? {
                StreamOutcome::Streamed(r) => return r,
                StreamOutcome::Json(s, val) => {
                    status = s;
                    v = val;
                }
            }
        }
        if kind == StreamKind::OpenAiChat && status == 400 && !self.no_stream_options.get() && http_error(status, &v).contains("stream_options") {
            self.no_stream_options.set(true);
            if let Some(obj) = body.as_object_mut() {
                obj.remove("stream_options");
            }
            match self.post_stream(stream, kind, &body)? {
                StreamOutcome::Streamed(r) => return r,
                StreamOutcome::Json(s, val) => {
                    status = s;
                    v = val;
                }
            }
        }
        let refused = self.cfg.protocol == Protocol::OpenAi
            && status == 400
            && !self.tools.is_empty()
            && !self.no_reasoning.get()
            && self.reasoning_effort().is_none()
            && http_error(status, &v).contains("reasoning_effort");
        if refused {
            self.no_reasoning.set(true);
            body["reasoning_effort"] = json!("none");
            return match self.post_stream(stream, kind, &body)? {
                StreamOutcome::Streamed(r) => r,
                StreamOutcome::Json(200, v) => Ok(reply(self.cfg.protocol, &v)),
                StreamOutcome::Json(status, v) => Err(http_error(status, &v)),
            };
        }
        if status != 200 {
            return Err(http_error(status, &v));
        }
        Ok(reply(self.cfg.protocol, &v))
    }

    /// One Go model on its own protocol, falling through to the next protocol when
    /// the gateway names a mismatch (or a per-path credential refusal). A model the
    /// map does not know starts on chat completions, so new models keep working.
    fn go_request(&self) -> Result<Reply, String> {
        let mapped = go_protocol(&self.cfg.model);
        let mut order = vec![mapped];
        for p in [GoProtocol::Chat, GoProtocol::Responses, GoProtocol::Messages, GoProtocol::Gemini] {
            if p != mapped {
                order.push(p);
            }
        }
        let mut first_err: Option<String> = None;
        for protocol in order {
            let mut body = self.go_body(protocol);
            if protocol == GoProtocol::Chat && !self.tools.is_empty() && self.no_reasoning.get() && self.reasoning_effort().is_none() {
                body["reasoning_effort"] = json!("none");
            }
            if protocol == GoProtocol::Chat {
                let (status, v) = match self.go_chat_post(&mut body)? {
                    GoChatOutcome::Reply(reply) => return Ok(reply),
                    GoChatOutcome::Refused { status, body } => (status, body),
                };
                // As on plain OpenAI endpoints: ask again once with reasoning effort
                // "none" when the refusal names it — unless the user chose an effort, whose
                // refusal is shown instead (#10241).
                let refused = status == 400
                    && !self.tools.is_empty()
                    && !self.no_reasoning.get()
                    && self.reasoning_effort().is_none()
                    && http_error(status, &v).contains("reasoning_effort");
                if refused {
                    self.no_reasoning.set(true);
                    body["reasoning_effort"] = json!("none");
                    match self.go_chat_post(&mut body)? {
                        GoChatOutcome::Reply(reply) => return Ok(reply),
                        GoChatOutcome::Refused { status, body: v } => {
                            let e = http_error(status, &v);
                            if first_err.is_none() {
                                first_err = Some(e.clone());
                            }
                            if !should_try_next_go(status, &v) {
                                return Err(e);
                            }
                            continue;
                        }
                    }
                }
                let e = http_error(status, &v);
                if first_err.is_none() {
                    first_err = Some(e.clone());
                }
                if !should_try_next_go(status, &v) {
                    return Err(e);
                }
                continue;
            }
            let (status, v) = self.go_post(protocol, &body)?;
            if status == 200 {
                let made = Self::go_reply(protocol, &v);
                if protocol == GoProtocol::Gemini {
                    // Remember thought signatures for the next tool request in this turn.
                    let mut sigs = self.gemini_sigs.borrow_mut();
                    for (call, sig) in made.calls.iter().zip(go_gemini_signatures(&v)) {
                        if let Some(s) = sig {
                            sigs.insert(call.id.clone(), s);
                        }
                    }
                }
                return Ok(made);
            }
            let e = http_error(status, &v);
            if first_err.is_none() {
                first_err = Some(e.clone());
            }
            if !should_try_next_go(status, &v) {
                return Err(e);
            }
        }
        Err(first_err.unwrap_or_else(|| "the request ended without an answer".to_string()))
    }

    /// One Go Chat Completions attempt: streams SSE when the host supports it,
    /// otherwise uses the plain JSON reply. Both paths keep reasoning as thought text.
    fn go_chat_post(&self, body: &mut Value) -> Result<GoChatOutcome, String> {
        let Some(stream) = &self.cfg.http_stream else {
            let (status, v) = self.go_post(GoProtocol::Chat, body)?;
            return Ok(match status {
                200 => GoChatOutcome::Reply(go_chat_reply(&v)),
                _ => GoChatOutcome::Refused { status, body: v },
            });
        };
        body["stream"] = json!(true);
        if !self.no_stream_options.get() {
            body["stream_options"] = json!({"include_usage": true});
        }
        let (mut status, mut v) = match self.go_post_stream(stream, body)? {
            StreamOutcome::Streamed(reply) => return reply.map(GoChatOutcome::Reply),
            StreamOutcome::Json(status, v) => (status, v),
        };
        if status == 400 && !self.no_stream_options.get() && http_error(status, &v).contains("stream_options") {
            self.no_stream_options.set(true);
            if let Some(obj) = body.as_object_mut() {
                obj.remove("stream_options");
            }
            match self.go_post_stream(stream, body)? {
                StreamOutcome::Streamed(reply) => return reply.map(GoChatOutcome::Reply),
                StreamOutcome::Json(s, val) => {
                    status = s;
                    v = val;
                }
            }
        }
        Ok(match status {
            200 => GoChatOutcome::Reply(go_chat_reply(&v)),
            _ => GoChatOutcome::Refused { status, body: v },
        })
    }

    /// The `tools` value for one Go protocol, or nothing when the loop has no
    /// tools: one place instead of an `is_empty` check in every arm below.
    fn go_tools(&self, protocol: GoProtocol) -> Option<Value> {
        if self.tools.is_empty() {
            return None;
        }
        Some(match protocol {
            GoProtocol::Responses => Value::Array(responses_tools(&self.tools)),
            GoProtocol::Messages => Value::Array(go_anthropic_tools(&self.tools)),
            GoProtocol::Gemini => json!([{"functionDeclarations": go_gemini_tools(&self.tools)}]),
            GoProtocol::Chat => Value::Array(self.tools.clone()),
        })
    }

    /// The request body for one Go protocol from the OpenAI-shaped history. Chat
    /// reuses the endpoint body; the others convert it (each carries the system
    /// note the way its protocol takes it).
    fn go_body(&self, protocol: GoProtocol) -> Value {
        match protocol {
            GoProtocol::Chat => self.body(),
            GoProtocol::Responses => {
                let mut body = json!({"model": self.cfg.model, "input": responses_input(&self.note, &self.history)});
                if let Some(tools) = self.go_tools(protocol) {
                    body["tools"] = tools;
                }
                body
            }
            GoProtocol::Messages => {
                let mut body = json!({
                    "model": self.cfg.model,
                    "max_tokens": ANTHROPIC_MAX_TOKENS,
                    "system": self.note,
                    "messages": go_anthropic_messages(&self.history),
                });
                if let Some(tools) = self.go_tools(protocol) {
                    body["tools"] = tools;
                }
                body
            }
            GoProtocol::Gemini => {
                let mut body = json!({"contents": go_gemini_contents(&self.history, &self.gemini_sigs.borrow())});
                body["systemInstruction"] = json!({"parts": [{"text": self.note}]});
                if let Some(tools) = self.go_tools(protocol) {
                    body["tools"] = tools;
                }
                body
            }
        }
    }

    /// A non-chat Go answer as the tool loop's Reply.
    fn go_reply(protocol: GoProtocol, body: &Value) -> Reply {
        match protocol {
            GoProtocol::Chat => go_chat_reply(body),
            GoProtocol::Responses => go_responses_reply(body),
            GoProtocol::Messages => go_messages_reply(body),
            GoProtocol::Gemini => go_gemini_reply(body),
        }
    }

    fn responses_body(&self) -> Value {
        let mut input = responses_input(&self.note, &self.history);
        for item in &mut input {
            let parts = if item["role"] == "user" {
                item["content"].as_array_mut()
            } else if item["type"] == "function_call_output" {
                item["output"].as_array_mut()
            } else {
                None
            };
            if let Some(parts) = parts {
                for part in parts.iter_mut().filter(|p| p["type"] == "input_image") {
                    part["detail"] = json!("auto");
                }
            }
        }
        let mut body = responses_body(&self.cfg.model, Value::Array(input), self.reasoning_effort());
        if !self.tools.is_empty() {
            let mut tools = responses_tools(&self.tools);
            for tool in &mut tools {
                // MCP schemas may have optional properties. Responses defaults to strict schemas.
                tool["strict"] = json!(false);
            }
            body["tools"] = Value::Array(tools);
        }
        body
    }

    /// Whether outgoing Chat Completions / Messages requests should include top-level
    /// `cache_control` for Anthropic prompt caching (native Anthropic-compatible endpoints, or
    /// OpenRouter requests targeting Anthropic/Claude models).
    fn should_send_cache_control(&self) -> bool {
        if self.no_cache_control.get() {
            return false;
        }
        match self.cfg.protocol {
            Protocol::Anthropic => true,
            Protocol::OpenAi => is_openrouter(&self.cfg.base_url) && is_anthropic_model(&self.cfg.model),
        }
    }

    /// The request body in the endpoint's shape: the system note is a message for OpenAI and a
    /// top-level field for Anthropic.
    fn body(&self) -> Value {
        let mut body = match self.cfg.protocol {
            Protocol::OpenAi => {
                let messages = openai_chat_messages(&self.note, &self.history);
                let mut body = json!({"model": self.cfg.model, "messages": messages});
                if let Some(effort) = self.reasoning_effort() {
                    // The user's choice goes out on every request, ahead of any `none` the
                    // endpoint once asked for (#10241).
                    body["reasoning_effort"] = json!(effort);
                }
                if !self.tools.is_empty() {
                    body["tools"] = Value::Array(self.tools.clone());
                    if self.no_reasoning.get() && self.reasoning_effort().is_none() {
                        body["reasoning_effort"] = json!("none");
                    }
                }
                body
            }
            Protocol::Anthropic => {
                let mut body = json!({
                    "model": self.cfg.model,
                    "max_tokens": ANTHROPIC_MAX_TOKENS,
                    "system": self.note,
                    "messages": &self.history,
                });
                if !self.tools.is_empty() {
                    body["tools"] = Value::Array(self.tools.clone());
                }
                body
            }
        };
        if self.should_send_cache_control() {
            body["cache_control"] = ephemeral_cache_control();
        }
        body
    }

    fn post_to(&self, url: String, headers: Vec<(String, String)>, body: &Value) -> Result<(u16, Value), String> {
        let req = HttpRequest { method: "POST", url, headers, body: Some(body.to_string().into_bytes()), timeout_s: self.limit_s() };
        self.send(req)
    }

    fn uses_responses(&self) -> bool {
        self.cfg.protocol == Protocol::OpenAi && self.cfg.openai_responses
    }

    fn post_headers_and_url(&self, accept_sse: bool) -> (String, Vec<(String, String)>) {
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        if accept_sse {
            headers.push(("Accept".to_string(), "text/event-stream, application/json".to_string()));
        }
        let url = match self.cfg.protocol {
            Protocol::OpenAi if self.uses_responses() => responses_url(&self.cfg.base_url),
            Protocol::OpenAi => format!("{}/chat/completions", self.cfg.base_url),
            Protocol::Anthropic => {
                headers.push(("anthropic-version".to_string(), ANTHROPIC_VERSION.to_string()));
                endpoint(&self.cfg.base_url, "messages")
            }
        };
        if let Some(k) = &self.cfg.key {
            match self.cfg.protocol {
                Protocol::OpenAi => headers.push(("Authorization".into(), format!("Bearer {k}"))),
                Protocol::Anthropic => headers.push(("x-api-key".into(), k.clone())),
            }
        }
        (url, headers)
    }

    fn post(&self, body: &Value) -> Result<(u16, Value), String> {
        let (url, headers) = self.post_headers_and_url(false);
        self.post_to(url, headers, body)
    }

    fn post_stream(&self, stream: &HttpStreamFn, kind: StreamKind, body: &Value) -> Result<StreamOutcome, String> {
        let (url, headers) = self.post_headers_and_url(true);
        let req = HttpRequest { method: "POST", url, headers, body: Some(body.to_string().into_bytes()), timeout_s: self.limit_s() };
        self.send_stream(stream, kind, req)
    }

    /// Headers for one Go protocol attempt: always the session header, and the
    /// Bearer key (Go speaks Bearer on every path, unlike `x-api-key`).
    fn go_headers(&self, protocol: GoProtocol, accept_sse: bool) -> Vec<(String, String)> {
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        if accept_sse {
            headers.push(("Accept".to_string(), "text/event-stream, application/json".to_string()));
        }
        headers.push(("x-opencode-session".to_string(), self.session_id.clone()));
        if protocol == GoProtocol::Messages {
            headers.push(("anthropic-version".to_string(), ANTHROPIC_VERSION.to_string()));
        }
        if let Some(k) = &self.cfg.key {
            headers.push(("Authorization".into(), format!("Bearer {k}")));
        }
        headers
    }

    /// POST for one Go protocol attempt: its own URL, always the session header,
    /// and the Bearer key (Go speaks Bearer on every path, unlike `x-api-key`).
    fn go_post(&self, protocol: GoProtocol, body: &Value) -> Result<(u16, Value), String> {
        let headers = self.go_headers(protocol, false);
        self.post_to(go_url(&self.cfg.model, protocol), headers, body)
    }

    /// POST a streaming Chat Completions request to its Go endpoint.
    fn go_post_stream(&self, stream: &HttpStreamFn, body: &Value) -> Result<StreamOutcome, String> {
        let headers = self.go_headers(GoProtocol::Chat, true);
        let req = HttpRequest {
            method: "POST",
            url: go_url(&self.cfg.model, GoProtocol::Chat),
            headers,
            body: Some(body.to_string().into_bytes()),
            timeout_s: self.limit_s(),
        };
        self.send_stream(stream, StreamKind::OpenAiChat, req)
    }

    /// The request runs on a thread of its own so that Stop does not wait for the model: a
    /// cancelled one is abandoned (the host's own timeout ends it) and its answer dropped.
    fn send(&self, req: HttpRequest) -> Result<(u16, Value), String> {
        let (tx, rx) = channel();
        let http = self.cfg.http.clone();
        let started = std::time::Instant::now();
        // No thread for the request: it fails with the operating system's reason.
        crate::worker::spawn("agent request", move || {
            let _ = tx.send(http(&req));
        })
        .map_err(|e| e.to_string())?;
        // The host ends the request at the limit; a few seconds more is the backstop for one
        // that does not.
        let backstop = Duration::from_secs(self.limit_s().saturating_add(5));
        let (status, bytes) = loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err("cancelled by the user".into());
            }
            match rx.recv_timeout(CANCEL_POLL) {
                Ok(r) => break r.map_err(|e| request_error(e, started.elapsed(), self.limit_s()))?,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if started.elapsed() < backstop => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Err(timed_out(self.limit_s())),
                Err(_) => return Err("the request ended without an answer".into()),
            }
        };
        Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
    }

    /// Runs a streaming SSE request on its own thread, emitting live chunks as lines arrive and
    /// checking cancellation between every line so Stop is instant.
    fn send_stream(&self, stream: &HttpStreamFn, kind: StreamKind, req: HttpRequest) -> Result<StreamOutcome, String> {
        let (tx, rx) = channel();
        let stream = stream.clone();
        let events = self.events.clone();
        let wake = self.wake.clone();
        let turn_cancel = self.cancel.clone();
        let req_cancel = Arc::new(AtomicBool::new(false));
        let stop = req_cancel.clone();
        let started = std::time::Instant::now();
        // No thread for the stream: as in `send`, it fails with the operating system's reason.
        crate::worker::spawn("agent stream", move || {
            let cancelled = || stop.load(Ordering::Relaxed) || turn_cancel.load(Ordering::Relaxed);
            let mut framer = SseFramer::default();
            let mut parser = SseParser::new(kind);
            let mut emit_chunk = |thought: bool, text: &str| {
                if !text.is_empty() && !cancelled() {
                    let _ = events.send(Event::Text { thought, text: text.to_string() });
                    wake();
                }
            };
            let result = stream(&req, &mut |line: &str| {
                if cancelled() {
                    return false;
                }
                if let Some((ev, data)) = framer.push_line(line) {
                    parser.on_event(&ev, &data, &mut emit_chunk);
                }
                !cancelled()
            });
            let outcome = result.map(|resp| {
                if resp.streamed {
                    if !cancelled()
                        && let Some((ev, data)) = framer.flush()
                    {
                        parser.on_event(&ev, &data, &mut emit_chunk);
                    }
                    if cancelled() {
                        StreamOutcome::Streamed(Err("cancelled by the user".into()))
                    } else {
                        StreamOutcome::Streamed(parser.into_reply(&mut emit_chunk))
                    }
                } else {
                    StreamOutcome::Json(resp.status, serde_json::from_slice(&resp.body).unwrap_or(Value::Null))
                }
            });
            let _ = tx.send(outcome);
        })
        .map_err(|e| e.to_string())?;
        let backstop = Duration::from_secs(self.limit_s().saturating_add(5));
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                req_cancel.store(true, Ordering::Relaxed);
                return Err("cancelled by the user".into());
            }
            match rx.recv_timeout(CANCEL_POLL) {
                Ok(r) => return r.map_err(|e| request_error(e, started.elapsed(), self.limit_s())),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if started.elapsed() < backstop => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    req_cancel.store(true, Ordering::Relaxed);
                    return Err(timed_out(self.limit_s()));
                }
                Err(_) => {
                    req_cancel.store(true, Ordering::Relaxed);
                    return Err("the request ended without an answer".into());
                }
            }
        }
    }
}

impl Worker {
    /// The endpoint's request timeout, in range.
    fn limit_s(&self) -> u64 {
        self.cfg.request_timeout_s.clamp(super::agents::MIN_REQUEST_TIMEOUT_S, super::agents::MAX_REQUEST_TIMEOUT_S)
    }
}

/// What the chat says when a request ran out of time: the limit, and where to raise it.
pub fn timed_out(limit_s: u64) -> String {
    tr!("ui.ai_request_timed_out", seconds = &limit_s.to_string())
}

/// A failed request as people read it: one that ran into the endpoint's request timeout (the
/// host says so, or it failed at the limit) says the limit and where to raise it.
pub fn request_error(error: String, elapsed: Duration, limit_s: u64) -> String {
    if error.starts_with("timeout: global") || elapsed >= Duration::from_secs(limit_s) { timed_out(limit_s) } else { error }
}

/// An endpoint's refusal as people read it.
pub fn http_error(status: u16, body: &Value) -> String {
    let detail =
        body.pointer("/error/message").or_else(|| body.get("error")).and_then(Value::as_str).unwrap_or("").chars().take(300).collect::<String>();
    let what = match status {
        401 | 403 => tr!("ui.ai_http_key"),
        404 => tr!("ui.ai_http_not_found"),
        429 => tr!("ui.ai_http_busy"),
        413 => tr!("ui.ai_http_too_large"),
        _ => "",
    };
    format!(
        "HTTP {status}{}{}",
        if what.is_empty() { String::new() } else { format!(": {what}") },
        if detail.is_empty() { String::new() } else { format!(" ({detail})") }
    )
}

/// A tool call's arguments as an object: the JSON text a model sends (or an object, for servers
/// that send one), or why they cannot be used. Missing or empty arguments are an empty object.
fn tool_arguments(raw: Option<&Value>) -> Result<Value, String> {
    let text = match raw {
        None | Some(Value::Null) => return Ok(json!({})),
        Some(v @ Value::Object(_)) => return Ok(v.clone()),
        Some(Value::String(s)) => s.trim(),
        Some(_) => return Err("the tool arguments must be a JSON object".into()),
    };
    if text.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_str::<Value>(text) {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err("the tool arguments must be a JSON object".into()),
        Err(e) => Err(format!("the tool arguments were not valid JSON ({e}); send the call again with a JSON object")),
    }
}

/// A PDF as an Anthropic `document` block.
fn anthropic_document(name: &str, mime: &str, data: &str) -> Value {
    json!({"type": "document", "source": {"type": "base64", "media_type": mime, "data": data}, "title": name})
}

/// The message for what the user typed (and the view, pictures and PDFs, as the endpoint's own
/// content blocks).
fn user_message(protocol: Protocol, parts: &[PromptPart]) -> Value {
    let attached = parts.iter().any(|p| matches!(p, PromptPart::Image { .. } | PromptPart::Document { .. }));
    if !attached {
        let text: Vec<&str> = parts.iter().filter_map(|p| if let PromptPart::Text(t) = p { Some(t.as_str()) } else { None }).collect();
        return json!({"role": "user", "content": text.join("\n")});
    }
    let content: Vec<Value> = parts
        .iter()
        .map(|p| match (protocol, p) {
            (_, PromptPart::Text(t)) => json!({"type": "text", "text": t}),
            (Protocol::OpenAi, PromptPart::Image { mime, base64 }) => {
                json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{base64}")}})
            }
            (Protocol::Anthropic, PromptPart::Image { mime, base64 }) => {
                json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": base64}})
            }
            (Protocol::OpenAi, PromptPart::Document { name, mime, base64, .. }) => {
                json!({"type": "file", "file": {"filename": name, "file_data": format!("data:{mime};base64,{base64}")}})
            }
            (Protocol::Anthropic, PromptPart::Document { name, mime, base64, .. }) => anthropic_document(name, mime, base64),
        })
        .collect();
    json!({"role": "user", "content": content})
}

/// Whether a history message starts a turn: a user message that is not only tool results.
fn starts_a_turn(message: &Value) -> bool {
    message["role"] == "user" && !message["content"].as_array().is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "tool_result"))
}

/// Whether a request's error (from [`http_error`]) says the conversation is too long for the
/// model: a request too large (413), or a 400 that names the context window, a prompt too long,
/// or `max_tokens` needing to be at least 1.
fn context_full(error: &str) -> bool {
    if error.starts_with("HTTP 413") {
        return true;
    }
    let e = error.to_lowercase();
    e.starts_with("http 400")
        && [
            "context window",
            "context length",
            "context limit",
            "context_length",
            "maximum context",
            "prompt is too long",
            "too many tokens",
            "input is too long",
            "max_tokens must be at least 1",
            "max_completion_tokens must be at least 1",
        ]
        .iter()
        .any(|p| e.contains(p))
}

/// Removes the oldest turn (its message, replies and tool results) when a later turn is left, so
/// the history still starts at a user message. Returns how many messages went (0: one turn only).
fn drop_oldest_turn(history: &mut Vec<Value>) -> usize {
    let Some(next) = history.iter().enumerate().skip(1).find(|(_, m)| starts_a_turn(m)).map(|(i, _)| i) else { return 0 };
    history.drain(..next);
    next
}

/// One tool call the endpoint asked for.
#[derive(Debug)]
struct Call {
    id: String,
    name: String,
    /// The arguments as an object, or why they cannot be used.
    arguments: Result<Value, String>,
}

/// An answer from the endpoint, in the protocol's shape.
#[derive(Debug)]
struct Reply {
    /// Text to show: `(thought, text)` in the order it came.
    text: Vec<(bool, String)>,
    calls: Vec<Call>,
    /// The assistant message to keep in the history, in the endpoint's own shape. Tool calls are
    /// capped to the ones the loop answers, so every call kept here gets a result.
    assistant: Value,
    /// Why the answer stopped, as the turn-end reason the chat knows: empty for a normal end,
    /// `max_tokens` for an answer cut off at its length limit, `refusal` when the model declined.
    stop: &'static str,
    /// Whether text/thought chunks were already emitted live during SSE streaming.
    streamed: bool,
    /// Token / context-window usage reported with this answer, if any.
    usage: Option<Usage>,
}

fn parse_usage_obj(u: &Value) -> Option<Usage> {
    let base_input = u.get("input_tokens").or_else(|| u.get("prompt_tokens")).or_else(|| u.get("promptTokenCount")).and_then(Value::as_u64);
    let cache_create = u.get("cache_creation_input_tokens").and_then(Value::as_u64).unwrap_or(0);
    let cache_read = u.get("cache_read_input_tokens").and_then(Value::as_u64).unwrap_or(0);
    let input_tokens = match base_input {
        Some(n) => Some(n.saturating_add(cache_create).saturating_add(cache_read)),
        None if cache_create > 0 || cache_read > 0 => Some(cache_create.saturating_add(cache_read)),
        None => None,
    };
    let output_tokens =
        u.get("output_tokens").or_else(|| u.get("completion_tokens")).or_else(|| u.get("candidatesTokenCount")).and_then(Value::as_u64);
    let context_window = u.get("context_window").or_else(|| u.get("contextWindow")).or_else(|| u.get("max_tokens")).and_then(Value::as_u64);
    let usage = Usage { input_tokens, output_tokens, context_window, compact_window: None };
    (!usage.is_empty()).then_some(usage)
}

fn body_usage(body: &Value) -> Option<Usage> {
    body.get("usage").or_else(|| body.get("usageMetadata")).and_then(parse_usage_obj)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    OpenAiChat,
    Anthropic,
    Responses,
}

enum StreamOutcome {
    Streamed(Result<Reply, String>),
    Json(u16, Value),
}

fn push_merged_text(out: &mut Vec<(bool, String)>, thought: bool, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    if let Some((last_thought, last_text)) = out.last_mut()
        && *last_thought == thought
    {
        last_text.push_str(chunk);
    } else {
        out.push((thought, chunk.to_string()));
    }
}

/// Frames `text/event-stream` lines into `(event, data)` messages.
#[derive(Default)]
struct SseFramer {
    event: String,
    data: String,
}

impl SseFramer {
    fn push_line(&mut self, line: &str) -> Option<(String, String)> {
        if line.is_empty() {
            return self.flush();
        }
        if line.starts_with(':') {
            return None;
        }
        if let Some(rest) = line.strip_prefix("event:") {
            self.event = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("data:") {
            let payload = rest.strip_prefix(' ').unwrap_or(rest);
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(payload);
        }
        None
    }

    fn flush(&mut self) -> Option<(String, String)> {
        if self.data.is_empty() {
            self.event.clear();
            return None;
        }
        let event = std::mem::take(&mut self.event);
        let data = std::mem::take(&mut self.data);
        Some((event, data))
    }
}

#[derive(Default)]
struct OpenAiStreamCall {
    id: String,
    name: String,
    arguments: String,
    /// Gemini requires this opaque signature on the same call in the next request.
    thought_signature: Option<String>,
}

/// Incremental SSE parser for OpenAI Chat Completions (`stream: true`).
#[derive(Default)]
struct OpenAiSse {
    text: Vec<(bool, String)>,
    content: String,
    reasoning_content: String,
    reasoning: String,
    /// `delta.reasoning_details` entries by their `index`, their fragments put back together.
    reasoning_details: std::collections::BTreeMap<usize, serde_json::Map<String, Value>>,
    refusal: String,
    finish_reason: Option<String>,
    calls: std::collections::BTreeMap<usize, OpenAiStreamCall>,
    usage: Usage,
    error: Option<String>,
}

impl OpenAiSse {
    fn on_event(&mut self, _event: &str, data: &str, emit: &mut dyn FnMut(bool, &str)) {
        let trimmed = data.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else { return };
        if v.get("error").is_some() && v.get("choices").is_none() {
            self.error = Some(http_error(200, &v));
            return;
        }
        if let Some(u) = body_usage(&v) {
            self.usage.merge(u);
        }
        let Some(choice) = v.pointer("/choices/0") else { return };
        if let Some(r) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(r.to_string());
        }
        let Some(delta) = choice.get("delta") else { return };
        if let Some(s) = delta.get("reasoning_content").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            self.reasoning_content.push_str(s);
            push_merged_text(&mut self.text, true, s);
            emit(true, s);
        }
        if let Some(s) = delta.get("reasoning").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            self.reasoning.push_str(s);
            push_merged_text(&mut self.text, true, s);
            emit(true, s);
        }
        if let Some(details) = delta.get("reasoning_details").and_then(Value::as_array) {
            self.add_reasoning_details(details);
        }
        if let Some(s) = delta.get("content").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            self.content.push_str(s);
            push_merged_text(&mut self.text, false, s);
            emit(false, s);
        }
        if let Some(s) = delta.get("refusal").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            self.refusal.push_str(s);
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for tc in calls {
                let idx = tc.get("index").and_then(Value::as_u64).map_or_else(
                    || {
                        if tc.get("id").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
                            self.calls.len()
                        } else {
                            self.calls.len().saturating_sub(1)
                        }
                    },
                    |n| n as usize,
                );
                if idx >= 64 {
                    continue;
                }
                let entry = self.calls.entry(idx).or_default();
                if let Some(signature) = tc.pointer("/extra_content/google/thought_signature").and_then(Value::as_str) {
                    entry.thought_signature = Some(signature.to_owned());
                }
                if let Some(id) = tc.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    entry.id = id.to_string();
                }
                if let Some(name) = tc.pointer("/function/name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    entry.name.push_str(name);
                }
                if let Some(args) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                    entry.arguments.push_str(args);
                }
            }
        }
    }

    /// Streamed `reasoning_details` come in fragments: the entries of one `index` across chunks
    /// are one entry whose text, summary, encrypted data and signature arrive in pieces, and
    /// whose other members (type, id, format) arrive once. Put each back together so the next
    /// request replays it as the non-streaming reply would carry it ([`openai_reply`]).
    fn add_reasoning_details(&mut self, details: &[Value]) {
        for d in details {
            let Some(part) = d.as_object() else { continue };
            let idx = part.get("index").and_then(Value::as_u64).map_or_else(
                // No index: a new entry when its type changes, else more of the last one.
                || match self.reasoning_details.last_key_value() {
                    Some((k, last)) if part.get("type").is_none() || last.get("type") == part.get("type") => *k,
                    Some((k, _)) => k + 1,
                    None => 0,
                },
                |n| usize::try_from(n).unwrap_or(usize::MAX),
            );
            if idx >= 64 {
                continue;
            }
            let entry = self.reasoning_details.entry(idx).or_default();
            for (key, value) in part {
                if key == "index" {
                    continue;
                }
                let pieced = matches!(key.as_str(), "text" | "summary" | "data" | "signature");
                if let Some(so_far) = entry.get_mut(key) {
                    if let (true, Value::String(more), Value::String(text)) = (pieced, value, &mut *so_far) {
                        // A signature or encrypted data sent again whole is not doubled.
                        let resent = matches!(key.as_str(), "signature" | "data") && text.as_str() == more.as_str();
                        if !resent {
                            text.push_str(more);
                        }
                    } else if so_far.is_null() || so_far.as_str() == Some("") {
                        *so_far = value.clone();
                    }
                } else {
                    entry.insert(key.clone(), value.clone());
                }
            }
        }
    }

    fn into_reply(self) -> Result<Reply, String> {
        if let Some(e) = self.error {
            return Err(e);
        }
        let refused = !self.refusal.trim().is_empty();
        let stop = if refused { "refusal" } else { stop_reason(self.finish_reason.as_deref()) };
        let mut calls = Vec::new();
        let mut raw = Vec::new();
        if stop != "max_tokens" {
            for (i, (_, tc)) in self.calls.into_iter().take(32).enumerate() {
                let id = if tc.id.is_empty() { format!("call-{i}") } else { tc.id };
                let args_str = tc.arguments;
                let arguments = tool_arguments(Some(&Value::String(args_str.clone())));
                let mut call = json!({"id": id, "type": "function", "function": {"name": tc.name, "arguments": args_str}});
                if let Some(signature) = tc.thought_signature {
                    call["extra_content"] = json!({"google": {"thought_signature": signature}});
                }
                raw.push(call);
                calls.push(Call { id, name: tc.name, arguments });
            }
        }
        let mut assistant = json!({"role": "assistant", "content": if self.content.is_empty() { Value::Null } else { Value::String(self.content) }});
        if !self.reasoning_content.is_empty() {
            assistant["reasoning_content"] = Value::String(self.reasoning_content);
        }
        if !self.reasoning.is_empty() {
            assistant["reasoning"] = Value::String(self.reasoning);
        }
        if !self.reasoning_details.is_empty() {
            assistant["reasoning_details"] = Value::Array(self.reasoning_details.into_values().map(Value::Object).collect());
        }
        if !self.refusal.is_empty() {
            assistant["refusal"] = Value::String(self.refusal);
        }
        if !raw.is_empty() {
            assistant["tool_calls"] = Value::Array(raw);
        }
        let usage = (!self.usage.is_empty()).then_some(self.usage);
        Ok(Reply { text: self.text, calls, assistant, stop, streamed: true, usage })
    }
}

enum AnthropicStreamBlock {
    Text(String),
    Thinking { thinking: String, signature: String },
    ToolUse { id: String, name: String, input_json: String, initial_input: Option<Value> },
    Raw(Value),
}

/// Incremental SSE parser for the Anthropic Messages API (`stream: true`).
#[derive(Default)]
struct AnthropicSse {
    text: Vec<(bool, String)>,
    blocks: std::collections::BTreeMap<usize, AnthropicStreamBlock>,
    stop_reason: Option<String>,
    usage: Usage,
    error: Option<String>,
}

impl AnthropicSse {
    fn on_event(&mut self, event: &str, data: &str, emit: &mut dyn FnMut(bool, &str)) {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else { return };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or(event);
        match kind {
            "message_start" => {
                if let Some(u) = v.pointer("/message/usage").and_then(parse_usage_obj) {
                    self.usage.merge(u);
                }
            }
            "content_block_start" => {
                let idx = v.get("index").and_then(Value::as_u64).map_or(self.blocks.len(), |n| n as usize);
                if idx >= 128 {
                    return;
                }
                let Some(cb) = v.get("content_block") else { return };
                let block = match cb.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let initial = cb.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                        if !initial.is_empty() {
                            push_merged_text(&mut self.text, false, &initial);
                            emit(false, &initial);
                        }
                        AnthropicStreamBlock::Text(initial)
                    }
                    Some("thinking") => {
                        let initial = cb.get("thinking").and_then(Value::as_str).unwrap_or("").to_string();
                        let signature = cb.get("signature").and_then(Value::as_str).unwrap_or("").to_string();
                        if !initial.is_empty() {
                            push_merged_text(&mut self.text, true, &initial);
                            emit(true, &initial);
                        }
                        AnthropicStreamBlock::Thinking { thinking: initial, signature }
                    }
                    Some("tool_use") => {
                        let id = cb.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let name = cb.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                        let initial_input = cb.get("input").filter(|inp| inp.as_object().is_some_and(|o| !o.is_empty())).cloned();
                        AnthropicStreamBlock::ToolUse { id, name, input_json: String::new(), initial_input }
                    }
                    _ => AnthropicStreamBlock::Raw(cb.clone()),
                };
                self.blocks.insert(idx, block);
            }
            "content_block_delta" => {
                let idx = v.get("index").and_then(Value::as_u64).map_or(0, |n| n as usize);
                if idx >= 128 {
                    return;
                }
                let Some(delta) = v.get("delta") else { return };
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(s) = delta.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            if let Some(AnthropicStreamBlock::Text(buf)) = self.blocks.get_mut(&idx) {
                                buf.push_str(s);
                            } else {
                                self.blocks.insert(idx, AnthropicStreamBlock::Text(s.to_string()));
                            }
                            push_merged_text(&mut self.text, false, s);
                            emit(false, s);
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(s) = delta.get("thinking").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            if let Some(AnthropicStreamBlock::Thinking { thinking, .. }) = self.blocks.get_mut(&idx) {
                                thinking.push_str(s);
                            } else {
                                self.blocks.insert(idx, AnthropicStreamBlock::Thinking { thinking: s.to_string(), signature: String::new() });
                            }
                            push_merged_text(&mut self.text, true, s);
                            emit(true, s);
                        }
                    }
                    Some("signature_delta") => {
                        if let Some(sig) = delta.get("signature").and_then(Value::as_str)
                            && let Some(AnthropicStreamBlock::Thinking { signature, .. }) = self.blocks.get_mut(&idx)
                        {
                            signature.push_str(sig);
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(part) = delta.get("partial_json").and_then(Value::as_str)
                            && let Some(AnthropicStreamBlock::ToolUse { input_json, .. }) = self.blocks.get_mut(&idx)
                        {
                            input_json.push_str(part);
                        }
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(r) = v.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(r.to_string());
                }
                if let Some(u) = v.get("usage").and_then(parse_usage_obj) {
                    self.usage.merge(u);
                }
            }
            "error" => {
                self.error = Some(http_error(200, &v));
            }
            _ => {}
        }
    }

    fn into_reply(self) -> Result<Reply, String> {
        if let Some(e) = self.error {
            return Err(e);
        }
        let stop = stop_reason(self.stop_reason.as_deref());
        let mut calls = Vec::new();
        let mut kept = Vec::new();
        for (idx, block) in self.blocks.into_iter().take(128) {
            match block {
                AnthropicStreamBlock::Text(text) => {
                    kept.push(json!({"type": "text", "text": text}));
                }
                AnthropicStreamBlock::Thinking { thinking, signature } => {
                    let mut obj = json!({"type": "thinking", "thinking": thinking});
                    if !signature.is_empty() {
                        obj["signature"] = Value::String(signature);
                    }
                    kept.push(obj);
                }
                AnthropicStreamBlock::ToolUse { id, name, input_json, initial_input } => {
                    if stop == "max_tokens" || calls.len() >= 32 {
                        continue;
                    }
                    let call_id = if id.is_empty() { format!("toolu-{idx}") } else { id };
                    let arguments = if !input_json.trim().is_empty() {
                        tool_arguments(Some(&Value::String(input_json)))
                    } else if let Some(v) = initial_input {
                        tool_arguments(Some(&v))
                    } else {
                        Ok(json!({}))
                    };
                    let kept_input = arguments.clone().unwrap_or_else(|_| json!({}));
                    kept.push(json!({"type": "tool_use", "id": call_id, "name": name, "input": kept_input}));
                    calls.push(Call { id: call_id, name, arguments });
                }
                AnthropicStreamBlock::Raw(raw) => kept.push(raw),
            }
        }
        let usage = (!self.usage.is_empty()).then_some(self.usage);
        Ok(Reply { text: self.text, calls, assistant: json!({"role": "assistant", "content": kept}), stop, streamed: true, usage })
    }
}

/// Incremental SSE parser for the OpenAI Responses API (`stream: true`).
#[derive(Default)]
struct ResponsesSse {
    text: Vec<(bool, String)>,
    emitted_output_text: bool,
    final_response: Option<Value>,
    done_items: Vec<Value>,
    usage: Usage,
    error: Option<String>,
}

impl ResponsesSse {
    fn on_event(&mut self, event: &str, data: &str, emit: &mut dyn FnMut(bool, &str)) {
        let trimmed = data.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else { return };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or(event);
        match kind {
            "response.output_text.delta" => {
                if let Some(s) = v.get("delta").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    self.emitted_output_text = true;
                    push_merged_text(&mut self.text, false, s);
                    emit(false, s);
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(s) = v.get("delta").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    push_merged_text(&mut self.text, true, s);
                    emit(true, s);
                }
            }
            "response.output_item.done" => {
                if let Some(item) = v.get("item")
                    && self.done_items.len() < 128
                {
                    self.done_items.push(item.clone());
                }
            }
            "response.completed" | "response.incomplete" => {
                if let Some(resp) = v.get("response") {
                    if let Some(u) = body_usage(resp) {
                        self.usage.merge(u);
                    }
                    self.final_response = Some(resp.clone());
                }
            }
            "response.failed" | "error" => {
                let err = v.get("response").unwrap_or(&v);
                self.error = Some(http_error(200, err));
            }
            _ => {}
        }
    }

    fn into_reply(self, emit: &mut dyn FnMut(bool, &str)) -> Result<Reply, String> {
        if let Some(e) = self.error {
            return Err(e);
        }
        if let Some(resp) = self.final_response {
            let mut reply = responses_reply(&resp)?;
            if !self.emitted_output_text {
                for (thought, text) in &reply.text {
                    emit(*thought, text);
                }
            }
            let mut combined = self.text;
            if !self.emitted_output_text {
                for (thought, text) in reply.text {
                    push_merged_text(&mut combined, thought, &text);
                }
            }
            reply.text = combined;
            reply.streamed = true;
            if !self.usage.is_empty() {
                let mut merged = reply.usage.unwrap_or_default();
                merged.merge(self.usage);
                reply.usage = Some(merged);
            }
            return Ok(reply);
        }
        if !self.done_items.is_empty() {
            let synthetic = json!({"status": "completed", "output": self.done_items});
            let mut reply = responses_reply(&synthetic)?;
            if !self.emitted_output_text {
                for (thought, text) in &reply.text {
                    emit(*thought, text);
                }
            }
            reply.streamed = true;
            if !self.usage.is_empty() {
                reply.usage = Some(self.usage);
            }
            return Ok(reply);
        }
        if !self.text.is_empty() {
            let joined: String = self.text.iter().filter(|(thought, _)| !*thought).map(|(_, t)| t.as_str()).collect();
            let kept = if joined.is_empty() {
                Vec::new()
            } else {
                vec![json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": joined}]})]
            };
            let usage = (!self.usage.is_empty()).then_some(self.usage);
            return Ok(Reply {
                text: self.text,
                calls: Vec::new(),
                assistant: json!({"role": "assistant", "responses_output": kept}),
                stop: "",
                streamed: true,
                usage,
            });
        }
        Err(tr!("ui.ai_invalid_responses_reply").to_string())
    }
}

enum SseParser {
    OpenAiChat(OpenAiSse),
    Anthropic(AnthropicSse),
    Responses(ResponsesSse),
}

impl SseParser {
    fn new(kind: StreamKind) -> Self {
        match kind {
            StreamKind::OpenAiChat => Self::OpenAiChat(OpenAiSse::default()),
            StreamKind::Anthropic => Self::Anthropic(AnthropicSse::default()),
            StreamKind::Responses => Self::Responses(ResponsesSse::default()),
        }
    }

    fn on_event(&mut self, event: &str, data: &str, emit: &mut dyn FnMut(bool, &str)) {
        match self {
            Self::OpenAiChat(p) => p.on_event(event, data, emit),
            Self::Anthropic(p) => p.on_event(event, data, emit),
            Self::Responses(p) => p.on_event(event, data, emit),
        }
    }

    fn into_reply(self, emit: &mut dyn FnMut(bool, &str)) -> Result<Reply, String> {
        match self {
            Self::OpenAiChat(p) => p.into_reply(),
            Self::Anthropic(p) => p.into_reply(),
            Self::Responses(p) => p.into_reply(emit),
        }
    }
}

/// The turn-end reason for an Anthropic `stop_reason` or an OpenAI `finish_reason`. Anything
/// else, including a value a server made up, is a normal end.
fn stop_reason(reason: Option<&str>) -> &'static str {
    match reason {
        Some("max_tokens" | "length") => "max_tokens",
        Some("refusal" | "content_filter") => "refusal",
        _ => "",
    }
}

/// The answer in the endpoint's shape.
fn reply(protocol: Protocol, body: &Value) -> Reply {
    match protocol {
        Protocol::OpenAi => openai_reply(body),
        Protocol::Anthropic => anthropic_reply(body),
    }
}

/// A `reasoning_details` array safe to replay: streaming-only `index` members
/// are dropped (gateways reject them), thinking content is kept.
fn sanitize_reasoning_details(details: Option<&Value>) -> Option<Value> {
    let items = details?.as_array()?;
    if items.iter().all(|d| matches!(d, Value::Object(_)) && d.get("index").is_none()) {
        return Some(Value::Array(items.clone()));
    }
    let clean: Vec<Value> = items
        .iter()
        .filter_map(|d| {
            let mut c = d.as_object()?.clone();
            c.remove("index");
            Some(Value::Object(c))
        })
        .collect();
    Some(Value::Array(clean))
}

/// A Go Chat Completions JSON answer: the same OpenAI shape, with its reasoning
/// shown as thought text (streamed chunks do this in [`OpenAiSse`]).
fn go_chat_reply(body: &Value) -> Reply {
    let mut reply = openai_reply(body);
    let message = body.pointer("/choices/0/message");
    let mut text = Vec::new();
    for key in ["reasoning_content", "reasoning"] {
        if let Some(t) = message.and_then(|m| m.get(key)).and_then(Value::as_str).filter(|t| !t.is_empty()) {
            text.push((true, t.to_string()));
        }
    }
    if let Some(t) = message.and_then(|m| m.get("content")).and_then(Value::as_str).filter(|t| !t.is_empty()) {
        text.push((false, t.to_string()));
    }
    reply.text = text;
    reply
}

fn openai_reply(body: &Value) -> Reply {
    let message = body.pointer("/choices/0/message").cloned().unwrap_or(Value::Null);
    let text = message.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()).map(|t| vec![(false, t.to_string())]).unwrap_or_default();
    let refused = message.get("refusal").and_then(Value::as_str).is_some_and(|r| !r.trim().is_empty());
    let stop = if refused { "refusal" } else { stop_reason(body.pointer("/choices/0/finish_reason").and_then(Value::as_str)) };
    // No more than the loop answers: every call kept here must get a `tool` message. A call cut
    // off at the length limit is incomplete, so none is run or kept.
    let raw: Vec<Value> = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .filter(|_| stop != "max_tokens")
        .map(|a| a.iter().take(32).cloned().collect())
        .unwrap_or_default();
    let calls = raw
        .iter()
        .enumerate()
        .map(|(i, c)| Call {
            id: c.get("id").and_then(Value::as_str).map_or_else(|| format!("call-{i}"), str::to_string),
            name: c.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string(),
            arguments: tool_arguments(c.pointer("/function/arguments")),
        })
        .collect();
    let mut assistant = json!({"role": "assistant", "content": message.get("content").cloned().unwrap_or(Value::Null)});
    // Thinking models (Kimi K3 and kin) need their reasoning back on the next
    // tool request: replay exactly what the endpoint sent, nothing invented.
    for key in ["reasoning_content", "reasoning", "refusal"] {
        if let Some(v) = message.get(key)
            && !v.is_null()
        {
            assistant[key] = v.clone();
        }
    }
    if let Some(clean) = sanitize_reasoning_details(message.get("reasoning_details")) {
        assistant["reasoning_details"] = clean;
    }
    if !raw.is_empty() {
        assistant["tool_calls"] = Value::Array(raw);
    }
    Reply { text, calls, assistant, stop, streamed: false, usage: body_usage(body) }
}

fn anthropic_reply(body: &Value) -> Reply {
    let content = body.get("content").cloned().unwrap_or(Value::Null);
    let stop = stop_reason(body.get("stop_reason").and_then(Value::as_str));
    let mut text = Vec::new();
    let mut calls = Vec::new();
    let assistant = match &content {
        Value::Array(blocks) => {
            // Keep the answer as it came (thinking blocks and signatures included), but leave out
            // tool calls beyond the loop's cap so every `tool_use` kept gets its `tool_result`.
            let mut kept = Vec::new();
            for (i, block) in blocks.iter().take(128).enumerate() {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = block.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                            text.push((false, t.to_string()));
                        }
                        kept.push(block.clone());
                    }
                    Some("thinking") => {
                        let thought = block.get("thinking").or_else(|| block.get("text"));
                        if let Some(t) = thought.and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                            text.push((true, t.to_string()));
                        }
                        kept.push(block.clone());
                    }
                    // A call cut off at the length limit has incomplete input: not run, not kept.
                    Some("tool_use") if stop == "max_tokens" => {}
                    Some("tool_use") if calls.len() < 32 => {
                        calls.push(Call {
                            id: block.get("id").and_then(Value::as_str).map_or_else(|| format!("toolu-{i}"), str::to_string),
                            name: block.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                            arguments: match block.get("input") {
                                None | Some(Value::Null) => Ok(json!({})),
                                Some(v @ Value::Object(_)) => Ok(v.clone()),
                                Some(_) => Err("the tool arguments must be a JSON object".into()),
                            },
                        });
                        kept.push(block.clone());
                    }
                    Some("tool_use") => {}
                    _ => kept.push(block.clone()),
                }
            }
            json!({"role": "assistant", "content": kept})
        }
        // An endpoint that answers with plain text instead of content blocks.
        Value::String(s) => {
            if !s.trim().is_empty() {
                text.push((false, s.clone()));
            }
            json!({"role": "assistant", "content": content.clone()})
        }
        _ => json!({"role": "assistant", "content": content.clone()}),
    };
    Reply { text, calls, assistant, stop, streamed: false, usage: body_usage(body) }
}

/// Keeps every picture and PDF the newest message carries (the one being sent, which may carry
/// several) and the newest `keep` pictures and `keep` PDFs in the rest of the history (pictures the
/// user attached and the tool results' screenshots and overlays alike), and swaps every older one
/// for a short note, so the model still knows it was shown. Text is never touched. Pictures come as
/// OpenAI `image_url` parts (in user `content` or tool `tool_images`) or Anthropic `image` blocks
/// (in user `content` or `tool_result.content`), PDFs as `file` parts or `document` blocks,
/// depending on the endpoint. True when one was swapped.
fn drop_old_views(history: &mut [Value], keep: usize) -> bool {
    let newest = history.iter().rposition(starts_a_turn);
    let (mut pictures, mut documents) = (0, 0);
    let mut dropped = false;
    let mut visit = |part: &mut Value| {
        let (seen, note) = match part.get("type").and_then(Value::as_str) {
            Some("image_url" | "image") => (&mut pictures, DROPPED_VIEW_NOTE),
            Some("file" | "document") => (&mut documents, DROPPED_DOCUMENT_NOTE),
            _ => return,
        };
        *seen += 1;
        if *seen > keep {
            *part = json!({"type": "text", "text": note});
            dropped = true;
        }
    };
    for (i, msg) in history.iter_mut().enumerate().rev() {
        if let Some(tool_images) = msg.get_mut("tool_images").and_then(Value::as_array_mut) {
            for part in tool_images.iter_mut().rev() {
                if part.get("type").and_then(Value::as_str) == Some("image_url") {
                    visit(part);
                }
            }
        }
        // The message being sent keeps all of its own.
        if Some(i) == newest {
            continue;
        }
        let Some(content) = msg.get_mut("content").and_then(Value::as_array_mut) else { continue };
        for part in content.iter_mut().rev() {
            if part.get("type").and_then(Value::as_str) == Some("tool_result") {
                if let Some(nested) = part.get_mut("content").and_then(Value::as_array_mut) {
                    for sub in nested.iter_mut().rev() {
                        if sub.get("type").and_then(Value::as_str) == Some("image") {
                            visit(sub);
                        }
                    }
                }
            } else {
                visit(part);
            }
        }
    }
    dropped
}

/// The bytes of the pictures and PDFs in these messages, as sent (their text, base64 included).
fn media_bytes(history: &[Value]) -> usize {
    fn text(v: &Value) -> usize {
        match v {
            Value::String(s) => s.len(),
            Value::Array(a) => a.iter().map(text).sum(),
            Value::Object(o) => o.values().map(text).sum(),
            _ => 0,
        }
    }
    history
        .iter()
        .filter_map(|m| m.get("content").and_then(Value::as_array))
        .flatten()
        .filter(|p| matches!(p.get("type").and_then(Value::as_str), Some("image_url" | "image" | "file" | "document")))
        .map(text)
        .sum()
}

/// Takes Anthropic thinking blocks out of every earlier reply. Each one is signed against all
/// the conversation before it, so once a dropped view or trimmed message changes that, the API
/// refuses the whole request (#9417); leaving earlier thinking out is allowed. A reply that was
/// only thinking keeps a note, as the API takes no assistant message without content.
/// [`drop_thinking`] for the finished turns only: the turn under way keeps its reasoning, which
/// Anthropic needs back unchanged with the tool results it led to.
fn drop_finished_thinking(history: &mut [Value]) {
    let current = history.iter().rposition(starts_a_turn).unwrap_or(0);
    if let Some(finished) = history.get_mut(..current) {
        drop_thinking(finished);
    }
}

fn drop_thinking(history: &mut [Value]) {
    for msg in history.iter_mut().filter(|m| m["role"] == "assistant") {
        let Some(content) = msg.get_mut("content").and_then(Value::as_array_mut) else { continue };
        let before = content.len();
        content.retain(|b| !matches!(b.get("type").and_then(Value::as_str), Some("thinking" | "redacted_thinking")));
        if content.is_empty() && before > 0 {
            content.push(json!({"type": "text", "text": DROPPED_THINKING_NOTE}));
        }
    }
}

/// MCP `tools/list` as OpenAI function tools (the hidden ones left out).
pub fn openai_tools(list: &Value) -> Vec<Value> {
    list.get("tools")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(128)
                .filter_map(|t| {
                    let name = api_tool_name(t.get("name")?.as_str()?)?;
                    if HIDDEN_TOOLS.contains(&name.as_str()) {
                        return None;
                    }
                    let params = normalize_tool_schema(t.get("inputSchema"));
                    Some(json!({"type": "function", "function": {
                        "name": name,
                        "description": t.get("description").and_then(Value::as_str).unwrap_or(""),
                        "parameters": params,
                    }}))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// MCP `tools/list` as Anthropic tools (the hidden ones left out).
pub fn anthropic_tools(list: &Value) -> Vec<Value> {
    list.get("tools")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(128)
                .filter_map(|t| {
                    let name = api_tool_name(t.get("name")?.as_str()?)?;
                    if HIDDEN_TOOLS.contains(&name.as_str()) {
                        return None;
                    }
                    let schema = normalize_tool_schema(t.get("inputSchema"));
                    Some(json!({
                        "name": name,
                        "description": t.get("description").and_then(Value::as_str).unwrap_or(""),
                        "input_schema": schema,
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The offered tools' names, whichever shape the endpoint takes.
fn tool_names(list: &Value) -> Vec<String> {
    list.get("tools")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(128)
                .filter_map(|t| {
                    let name = api_tool_name(t.get("name")?.as_str()?)?;
                    (!HIDDEN_TOOLS.contains(&name.as_str())).then_some(name)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A tool's name as the model APIs take it (letters, digits, `_` and `-`, at most 64): a plugin
/// tool's `<plugin>.<entry>` is offered as `<plugin>__<entry>` (plugin and entry ids never hold
/// `_`). A name that still does not fit is not offered.
fn api_tool_name(name: &str) -> Option<String> {
    let api = name.replacen('.', "__", 1);
    (!api.is_empty() && api.len() <= 64 && api.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')).then_some(api)
}

/// The MCP name of the tool the model called by its API name: `<plugin>__<entry>` is the plugin
/// tool `<plugin>.<entry>`; any other name is the same in both.
fn mcp_tool_name(api: &str) -> String {
    match api.split_once("__") {
        Some((plugin, entry)) if solidcraft_engine::plugin::valid_id(plugin) && solidcraft_engine::plugin::valid_id(entry) => {
            format!("{plugin}.{entry}")
        }
        _ => api.to_string(),
    }
}

/// `{base}/v1/{path}`, whether the user's base URL ends in `/v1` or in the endpoint root the
/// provider's documentation gives (Anthropic's `https://api.anthropic.com`, DeepSeek's
/// `https://api.deepseek.com/anthropic`).
fn endpoint(base_url: &str, path: &str) -> String {
    let base = base_url.trim_end_matches('/');
    if base.to_ascii_lowercase().ends_with("/v1") { format!("{base}/{path}") } else { format!("{base}/v1/{path}") }
}

/// Headers for an Anthropic-compatible request: the version, and the key when there is one (which
/// only goes over HTTPS or to this computer).
fn anthropic_headers(base_url: &str, key: Option<&str>) -> Result<Vec<(String, String)>, String> {
    let mut headers = vec![("anthropic-version".to_string(), ANTHROPIC_VERSION.to_string())];
    if let Some(k) = key {
        if !super::agents::key_safe_for(base_url) {
            return Err(tr!("ui.ai_key_needs_https").to_string());
        }
        headers.push(("x-api-key".to_string(), k.to_string()));
    }
    Ok(headers)
}

/// The endpoint's models for the picker. The Messages API has no models endpoint at every
/// compatible provider (Qwen's has none), so a failure here leaves only the configured model.
pub fn anthropic_model_list(http: &HttpFn, base_url: &str, key: Option<&str>) -> Result<Vec<ModelInfo>, String> {
    let req = HttpRequest { method: "GET", url: endpoint(base_url, "models"), headers: anthropic_headers(base_url, key)?, body: None, timeout_s: 15 };
    let (status, bytes) = http(&req)?;
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status != 200 {
        return Err(http_error(status, &v));
    }
    Ok(listed_models(&v, "display_name")?
        .into_iter()
        .map(|(id, name)| ModelInfo { name: name.unwrap_or_else(|| id.clone()), id, description: String::new() })
        .collect())
}

/// Test an Anthropic-compatible endpoint: send the smallest message there is, so the check covers
/// the path, the key and the model even where there is no models endpoint to ask.
pub fn test_anthropic_endpoint(http: &HttpFn, base_url: &str, key: Option<&str>, model: &str) -> Result<String, String> {
    let model = model.trim();
    if model.is_empty() {
        return Err(tr!("ui.ai_need_model").to_string());
    }
    let mut headers = anthropic_headers(base_url, key)?;
    headers.push(("Content-Type".to_string(), "application/json".to_string()));
    let body = json!({"model": model, "max_tokens": 16, "messages": [{"role": "user", "content": "Hello"}]});
    let req = HttpRequest {
        method: "POST",
        url: endpoint(base_url, "messages"),
        headers,
        body: Some(body.to_string().into_bytes()),
        timeout_s: TEST_TIMEOUT_S,
    };
    let (status, bytes) = http(&req)?;
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status != 200 {
        return Err(http_error(status, &v));
    }
    Ok(tr!("ui.ai_test_answered", model = model))
}

/// A validated image returned by an MCP tool (such as `screenshot` or `compare_picture`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolImage {
    mime_type: String,
    data_base64: String,
}

impl ToolImage {
    fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime_type, self.data_base64)
    }

    fn openai_part(&self) -> Value {
        json!({"type": "image_url", "image_url": {"url": self.data_url()}})
    }

    fn anthropic_block(&self) -> Value {
        json!({"type": "image", "source": {"type": "base64", "media_type": self.mime_type, "data": self.data_base64}})
    }
}

/// Structured result of one MCP `tools/call`: bounded text, validated images, and error flag.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolOutput {
    text: String,
    images: Vec<ToolImage>,
    failed: bool,
}

impl ToolOutput {
    fn plain(text: String, failed: bool) -> Self {
        Self { text, images: Vec::new(), failed }
    }

    fn display_text(&self) -> String {
        if self.text.is_empty() && !self.images.is_empty() { TOOL_IMAGE_FALLBACK_TEXT.to_string() } else { self.text.chars().take(2000).collect() }
    }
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

/// Validates an MCP image content block (supported MIME type, size limit, canonical base64, and
/// image magic header).
fn validated_tool_image(mime: &str, data: &str) -> Option<ToolImage> {
    let mime_type = match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        _ => return None,
    };
    let data = data.trim();
    if data.is_empty() || data.len() > MAX_TOOL_IMAGE_BASE64 || !is_valid_base64(data) {
        return None;
    }
    let header = decode_base64_prefix(data, 12);
    if !matches_image_header(mime_type, &header) {
        return None;
    }
    Some(ToolImage { mime_type: mime_type.to_string(), data_base64: data.to_string() })
}

/// One OpenAI-shaped tool-result history item. Plain-text results stay a standard `tool` message;
/// images travel alongside in `tool_images` (stripped or expanded per wire protocol before sending,
/// and pruned by [`drop_old_views`]).
fn openai_tool_message(call_id: &str, output: &ToolOutput) -> Value {
    let mut msg = json!({"role": "tool", "tool_call_id": call_id, "content": output.text});
    if !output.images.is_empty() {
        msg["tool_images"] = Value::Array(output.images.iter().map(ToolImage::openai_part).collect());
    }
    msg
}

/// One Anthropic `tool_result` block. Plain-text results use string `content`; results with images
/// use Anthropic's native content block array (`text` + `image`).
fn anthropic_tool_result(tool_use_id: &str, output: &ToolOutput) -> Value {
    let content = if output.images.is_empty() {
        Value::String(output.text.clone())
    } else {
        let mut blocks = Vec::with_capacity(output.images.len() + usize::from(!output.text.is_empty()));
        if !output.text.is_empty() {
            blocks.push(json!({"type": "text", "text": output.text}));
        }
        blocks.extend(output.images.iter().map(ToolImage::anthropic_block));
        Value::Array(blocks)
    };
    json!({"type": "tool_result", "tool_use_id": tool_use_id, "content": content, "is_error": output.failed})
}

/// A tool call's result as bounded text and validated images for the model, plus whether it failed.
fn extract_tool_output(r: &Value) -> ToolOutput {
    let failed = r.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let mut text_parts: Vec<String> = Vec::new();
    let mut images: Vec<ToolImage> = Vec::new();
    if let Some(items) = r.get("content").and_then(Value::as_array) {
        for c in items.iter().take(16) {
            match c.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(t) = c.get("text").and_then(Value::as_str) {
                        text_parts.push(t.to_string());
                    }
                }
                Some("image") => {
                    let mime = c.get("mimeType").and_then(Value::as_str).unwrap_or("");
                    let data = c.get("data").and_then(Value::as_str).unwrap_or("");
                    if images.len() < MAX_TOOL_IMAGES
                        && let Some(img) = validated_tool_image(mime, data)
                    {
                        images.push(img);
                    } else {
                        text_parts.push(TOOL_IMAGE_FALLBACK_TEXT.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    let mut text = text_parts.join("\n");
    if text.len() > MAX_TOOL_TEXT {
        let mut cut = MAX_TOOL_TEXT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n…(cut)");
    }
    ToolOutput { text, images, failed }
}

/// What a tool call card says: the tool and, for `execute` and `batch`, the commands.
fn tool_title(name: &str, args: &Value) -> String {
    match name {
        "execute" => format!("execute: {}", args.get("command").and_then(Value::as_str).unwrap_or("?")),
        "batch" => {
            let ids: Vec<&str> = args
                .get("commands")
                .and_then(Value::as_array)
                .map(|c| c.iter().filter_map(|s| s.get("command").and_then(Value::as_str)).take(4).collect())
                .unwrap_or_default();
            format!("batch: {}", ids.join(", "))
        }
        _ => name.to_string(),
    }
}

/// Whether a `/models` row can hold a chat. Some endpoints list one row per API a model answers and
/// name that API in `type` as `<format>/<endpoint>` (`openai/chat-completions`,
/// `openai/image-generations`, `anthropic/messages`): only chat completions and messages can. A row
/// without a `type`, or with a bare word (`model`), is kept as before.
fn chat_capable(row: &Value) -> bool {
    match row.get("type").and_then(Value::as_str).and_then(|t| t.split_once('/')) {
        Some((_, endpoint)) => matches!(endpoint, "chat-completions" | "messages"),
        None => true,
    }
}

/// The ids of a `/models` body and the names the endpoint gives them (when not just the id), in
/// its order. The body is the endpoint's to write: an id that could not be sent back is left out,
/// as is a row for an API other than chat, an id is listed once, and a name is cut. A body
/// without a `data` array is no model list (a web page where the endpoint should be, say): an
/// error, so the picker says so and asks again later.
fn listed_models(body: &Value, name_key: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let Some(entries) = body.get("data").and_then(Value::as_array) else {
        return Err(tr!("ui.agent_chat_models_not_a_list").to_string());
    };
    let mut seen = std::collections::HashSet::new();
    Ok(entries
        .iter()
        .filter(|m| chat_capable(m))
        .filter_map(|m| {
            let id = m.get("id").and_then(Value::as_str).filter(|id| super::model_id_valid(id))?;
            if !seen.insert(id) {
                return None;
            }
            let name = m.get(name_key).and_then(Value::as_str).filter(|name| *name != id).map(|name| name.chars().take(MODEL_NAME_CAP).collect());
            Some((id.to_string(), name))
        })
        .take(MODEL_LIST_CAP)
        .collect())
}

/// `GET {base_url}/models`: the models, in the order the endpoint lists them. The picker shows the
/// ids, so an endpoint's own name for a model is its description.
fn model_entries(http: &HttpFn, base_url: &str, headers: Vec<(String, String)>) -> Result<Vec<ModelInfo>, String> {
    let req = HttpRequest { method: "GET", url: format!("{base_url}/models"), headers, body: None, timeout_s: 15 };
    let (status, bytes) = http(&req)?;
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status != 200 {
        return Err(http_error(status, &v));
    }
    Ok(listed_models(&v, "name")?.into_iter().map(|(id, name)| ModelInfo { name: id.clone(), id, description: name.unwrap_or_default() }).collect())
}

/// The endpoint's models for the picker.
pub fn model_list(http: &HttpFn, base_url: &str, key: Option<&str>, allow_insecure_http: bool) -> Result<Vec<ModelInfo>, String> {
    let mut headers = Vec::new();
    if let Some(k) = key {
        if !super::agents::key_allowed_for(base_url, allow_insecure_http) {
            return Err(tr!("ui.ai_key_needs_https").to_string());
        }
        headers.push(("Authorization".to_string(), format!("Bearer {k}")));
    }
    model_entries(http, base_url, headers)
}

/// Ask an endpoint for its models (Test connection): how many, and whether `model` is one.
pub fn test_endpoint(http: &HttpFn, base_url: &str, key: Option<&str>, model: &str, allow_insecure_http: bool) -> Result<String, String> {
    let mut headers = Vec::new();
    if let Some(k) = key {
        if !super::agents::key_allowed_for(base_url, allow_insecure_http) {
            return Err(tr!("ui.ai_key_needs_https").to_string());
        }
        headers.push(("Authorization".to_string(), format!("Bearer {k}")));
    }
    let models = model_entries(http, base_url, headers)?;
    let found = model.is_empty() || models.iter().any(|m| m.id == model);
    Ok(solidcraft_ui_text::format(
        if found { "ui.ai_test_ok" } else { "ui.ai_test_no_model" },
        &[("count", &models.len().to_string()), ("model", model)],
    ))
}

/// Test the Responses path itself with the configured model and reasoning effort.
pub fn test_responses_endpoint(
    http: &HttpFn,
    base_url: &str,
    key: Option<&str>,
    model: &str,
    allow_insecure_http: bool,
    effort: &str,
) -> Result<String, String> {
    let model = model.trim();
    if model.is_empty() {
        return Err(tr!("ui.ai_need_model").to_string());
    }
    let mut headers = vec![("Content-Type".into(), "application/json".into())];
    if let Some(key) = key {
        if !super::agents::key_allowed_for(base_url, allow_insecure_http) {
            return Err(tr!("ui.ai_key_needs_https").to_string());
        }
        headers.push(("Authorization".into(), format!("Bearer {key}")));
    }
    let effort = effort.trim();
    let mut body = responses_body(model, json!("Reply OK."), (!effort.is_empty()).then_some(effort));
    body["max_output_tokens"] = json!(64);
    let req =
        HttpRequest { method: "POST", url: responses_url(base_url), headers, body: Some(body.to_string().into_bytes()), timeout_s: TEST_TIMEOUT_S };
    let (status, bytes) = http(&req)?;
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status != 200 {
        return Err(http_error(status, &value));
    }
    responses_reply(&value)?;
    Ok(tr!("ui.ai_test_answered", model = model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_tools_become_function_tools_without_external_app_tools() {
        let list = json!({"tools": [
            {"name": "batch", "description": "Run commands", "inputSchema": {"type": "object", "properties": {"commands": {"type": "array"}}}},
            {"name": "crash_reports", "description": "x", "inputSchema": {"type": "object"}},
            {"name": "documents", "inputSchema": {"type": "object"}},
            {"name": "quit_app", "inputSchema": {"type": "object"}},
            {"name": "preferences", "inputSchema": {"type": "object"}},
            {"name": "agent_cursor", "inputSchema": {"type": "object"}},
            {"name": "measure"},
        ]});
        let t = openai_tools(&list);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0]["function"]["name"], "batch");
        assert_eq!(t[1]["function"]["parameters"]["type"], "object");
    }

    #[test]
    fn pictures_go_as_data_urls_and_text_alone_as_a_string() {
        assert_eq!(user_message(Protocol::OpenAi, &[PromptPart::Text("hi".into())])["content"], "hi");
        let m =
            user_message(Protocol::OpenAi, &[PromptPart::Text("hi".into()), PromptPart::Image { mime: "image/png".into(), base64: "AA==".into() }]);
        assert_eq!(m["content"][1]["image_url"]["url"], "data:image/png;base64,AA==");
        let a = user_message(
            Protocol::Anthropic,
            &[PromptPart::Text("hi".into()), PromptPart::Image { mime: "image/png".into(), base64: "AA==".into() }],
        );
        assert_eq!(a["content"][1]["type"], "image");
        assert_eq!(a["content"][1]["source"]["media_type"], "image/png");
        assert_eq!(a["content"][1]["source"]["data"], "AA==");
    }

    fn view(n: u8) -> Value {
        user_message(
            Protocol::OpenAi,
            &[PromptPart::Text(format!("look {n}")), PromptPart::Image { mime: "image/png".into(), base64: format!("V{n}") }],
        )
    }

    fn pictures(history: &[Value]) -> Vec<String> {
        history
            .iter()
            .filter_map(|m| m["content"].as_array())
            .flatten()
            .filter_map(|p| p.pointer("/image_url/url").and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn only_the_newest_views_stay_in_the_history_and_older_ones_become_a_note() {
        let mut h = vec![json!({"role": "system", "content": "note"}), view(1), json!({"role": "assistant", "content": "ok"}), view(2)];
        assert!(!drop_old_views(&mut h, 2));
        assert_eq!(pictures(&h).len(), 2, "two views fit, nothing is dropped");

        h.push(json!({"role": "user", "content": "plain text"}));
        h.push(view(3));
        h.push(view(4));
        assert!(drop_old_views(&mut h, 2));
        assert_eq!(pictures(&h), vec!["data:image/png;base64,V2", "data:image/png;base64,V3", "data:image/png;base64,V4"]);
        // The oldest view is a note now; the words sent with it, and every other message, stay.
        assert_eq!(h[1]["content"][0]["text"], "look 1");
        assert_eq!(h[1]["content"][1], json!({"type": "text", "text": DROPPED_VIEW_NOTE}));
        assert_eq!(h[0]["content"], "note");
        assert_eq!(h[4]["content"], "plain text");
    }

    #[test]
    fn a_long_chat_with_a_view_per_message_does_not_grow_without_end() {
        let mut h = vec![json!({"role": "system", "content": "note"})];
        let big = "A".repeat(200_000);
        for _ in 0..40 {
            h.push(user_message(
                Protocol::OpenAi,
                &[PromptPart::Text("again".into()), PromptPart::Image { mime: "image/png".into(), base64: big.clone() }],
            ));
            drop_old_views(&mut h, MAX_HISTORY_IMAGES);
            h.push(json!({"role": "assistant", "content": "done"}));
        }
        let size = json!({"messages": h}).to_string().len();
        assert_eq!(pictures(&h).len(), MAX_HISTORY_IMAGES + 1, "the newest message's, and two before it");
        assert!(size < (MAX_HISTORY_IMAGES + 2) * big.len(), "request body is {size} bytes");
    }

    /// Every picture and PDF of the message being sent goes (Review: eight attached photos reached
    /// an endpoint as their last two). PDFs go as the endpoint's own document parts; older ones,
    /// past `keep`, become a note as older pictures do.
    #[test]
    fn the_newest_message_keeps_all_its_pictures_and_pdfs() {
        let pdf =
            |n: u8| PromptPart::Document { name: format!("d{n}.pdf"), uri: String::new(), mime: "application/pdf".into(), base64: format!("D{n}") };
        let photo = |n: u8| PromptPart::Image { mime: "image/jpeg".into(), base64: format!("P{n}") };
        let mut parts = vec![PromptPart::Text("these".into())];
        parts.extend((1..=8).map(photo));
        parts.extend((1..=3).map(pdf));
        let mut h = vec![json!({"role": "system", "content": "note"}), user_message(Protocol::OpenAi, &parts)];
        assert!(!drop_old_views(&mut h, MAX_HISTORY_IMAGES));
        assert_eq!(pictures(&h).len(), 8, "every photo of the message goes");
        let files: Vec<&Value> = h[1]["content"].as_array().unwrap().iter().filter(|p| p["type"] == "file").collect();
        assert_eq!(files.len(), 3);
        assert_eq!(files[0]["file"], json!({"filename": "d1.pdf", "file_data": "data:application/pdf;base64,D1"}));
        h.push(json!({"role": "assistant", "content": "ok"}));
        h.push(user_message(Protocol::OpenAi, &[PromptPart::Text("next".into())]));
        assert!(drop_old_views(&mut h, MAX_HISTORY_IMAGES));
        assert_eq!(pictures(&h), vec!["data:image/jpeg;base64,P7", "data:image/jpeg;base64,P8"]);
        let kept: Vec<&str> =
            h[1]["content"].as_array().unwrap().iter().filter_map(|p| p.pointer("/file/filename").and_then(Value::as_str)).collect();
        assert_eq!(kept, ["d2.pdf", "d3.pdf"]);
        assert_eq!(h[1]["content"].as_array().unwrap().iter().filter(|p| p["text"] == DROPPED_DOCUMENT_NOTE).count(), 1);

        let anthropic = user_message(Protocol::Anthropic, &[PromptPart::Text("see".into()), pdf(1)]);
        assert_eq!(
            anthropic["content"][1],
            json!({"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": "D1"}, "title": "d1.pdf"})
        );
        // OpenCode Go turns the OpenAI-shaped history into each model family's own parts.
        let go = vec![user_message(Protocol::OpenAi, &[PromptPart::Text("see".into()), pdf(1)])];
        assert_eq!(go_anthropic_messages(&go)[0]["content"][1], anthropic["content"][1]);
        assert_eq!(
            responses_input("sys", &go)[1]["content"][1],
            json!({"type": "input_file", "filename": "d1.pdf", "file_data": "data:application/pdf;base64,D1"})
        );
        assert_eq!(
            go_gemini_contents(&go, &std::collections::HashMap::new())[0]["parts"][1],
            json!({"inlineData": {"mimeType": "application/pdf", "data": "D1"}})
        );
    }

    #[test]
    fn anthropic_views_are_dropped_the_same_way() {
        let view = |n: u8| {
            user_message(
                Protocol::Anthropic,
                &[PromptPart::Text(format!("look {n}")), PromptPart::Image { mime: "image/png".into(), base64: format!("V{n}") }],
            )
        };
        let mut h = vec![view(1), json!({"role": "assistant", "content": "ok"}), view(2), view(3), view(4)];
        drop_old_views(&mut h, 2);
        let kept: Vec<&str> =
            h.iter().filter_map(|m| m["content"].as_array()).flatten().filter_map(|p| p.pointer("/source/data").and_then(Value::as_str)).collect();
        assert_eq!(kept, vec!["V2", "V3", "V4"]);
        assert_eq!(h[0]["content"][0]["text"], "look 1");
        assert_eq!(h[0]["content"][1], json!({"type": "text", "text": DROPPED_VIEW_NOTE}));
    }

    #[test]
    fn a_too_large_request_says_so() {
        let e = http_error(413, &json!({"error": {"message": "Request body is too large."}}));
        assert!(e.starts_with("HTTP 413: "), "{e}");
        assert!(e.ends_with("(Request body is too large.)"), "{e}");
    }

    /// A scripted endpoint: one answer with a tool call, then a plain answer. The loop runs the
    /// tool (here without SolidCraft tools: an unknown tool fails) and reports the turn's end.
    #[test]
    fn the_tool_loop_runs_calls_and_ends_the_turn() {
        let answers = std::sync::Mutex::new(vec![
            json!({"choices": [{"message": {"role": "assistant", "content": "Done."}}]}),
            json!({"choices": [{"message": {"role": "assistant", "content": "Measuring.", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "measure", "arguments": "{}"}}]}}]}),
        ]);
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            let a = answers.lock().unwrap().pop().unwrap_or(json!({}));
            Ok((200, a.to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        b.prompt(&[PromptPart::Text("measure it".into())]);
        let events = wait_for_turn(&mut b);
        assert_eq!(events.first(), Some(&Event::ToolsAvailable(false)));
        assert!(events.iter().any(|e| matches!(e, Event::Ready { .. })), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, Event::Tool { status: Some(ToolStatus::Failed), .. })), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Done.")), "{events:?}");
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason.is_empty()), "{events:?}");
        // The second request carried the tool's answer.
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1]["messages"].as_array().unwrap().last().unwrap()["role"], "tool");
        b.shutdown(true);
    }

    /// Cancel while a model request is in flight ends the turn at once (the request is
    /// abandoned, its late answer dropped), leaves no half-finished round in the history and
    /// the next message goes through.
    #[test]
    fn cancelling_a_request_ends_the_turn_and_the_next_message_still_works() {
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = std::sync::Mutex::new(release_rx);
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            let n = {
                let mut l = log.lock().unwrap();
                l.push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
                l.len()
            };
            if n == 1 {
                // The first request hangs until the test lets it go, then answers late.
                let _ = release_rx.lock().unwrap().recv_timeout(Duration::from_secs(20));
                return Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "Too late."}}]}).to_string().into_bytes()));
            }
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "Steered."}}]}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        let wait = |b: &mut ApiBackend, events: &mut Vec<Event>| {
            let start = std::time::Instant::now();
            while !events.iter().any(|e| matches!(e, Event::TurnEnded { .. })) && start.elapsed() < Duration::from_secs(10) {
                events.extend(b.poll());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        b.prompt(&[PromptPart::Text("long job".into())]);
        let start = std::time::Instant::now();
        wait_for_seen(&seen);
        b.cancel();
        let mut events = Vec::new();
        wait(&mut b, &mut events);
        assert!(start.elapsed() < Duration::from_secs(8), "the turn ended while the request still hung");
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason == "cancelled"), "{events:?}");
        assert!(!events.iter().any(|e| matches!(e, Event::Text { .. } | Event::Error(_))), "{events:?}");
        // The next message is answered, and the late answer of the first never shows up.
        b.prompt(&[PromptPart::Text("[interrupted] do this instead".into())]);
        let mut events = Vec::new();
        wait(&mut b, &mut events);
        let _ = release_tx.send(());
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Steered.")), "{events:?}");
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason.is_empty()), "{events:?}");
        let sent = seen.lock().unwrap();
        let roles: Vec<&str> = sent[1]["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap_or("")).collect();
        assert_eq!(roles, ["system", "user", "user"], "no reply or tool call of the cancelled round is left");
        b.shutdown(true);
    }

    /// A conversation past the model's context window (#21294): the endpoint's refusal drops the
    /// oldest turn and asks again, so the conversation goes on; a message too long on its own
    /// says to start a new chat instead of failing the same way on every later message.
    #[test]
    fn a_conversation_past_the_context_window_drops_its_oldest_turn() {
        // Before the chat's thread starts: it writes the trimmed-context note, and another test
        // installing the catalogs between that and the `tr!` below made the two differ (#33223).
        crate::i18n::install();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            let body: Value = serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap();
            let users = body["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "user").count();
            let huge = body.to_string().contains("huge");
            log.lock().unwrap().push(body);
            if users > 2 || huge {
                let refusal = json!({"error": {"message": "prompt is too long: 267259 tokens > 262135 maximum"}});
                return Ok((400, refusal.to_string().into_bytes()));
            }
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        for text in ["one", "two"] {
            b.prompt(&[PromptPart::Text(text.into())]);
            let events = wait_for_turn(&mut b);
            assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason.is_empty()), "{events:?}");
        }
        b.prompt(&[PromptPart::Text("three".into())]);
        let events = wait_for_turn(&mut b);
        assert!(!events.iter().any(|e| matches!(e, Event::Error(_))), "{events:?}");
        let note = tr!("ui.agent_chat_context_trimmed");
        assert_ne!(note, "ui.agent_chat_context_trimmed", "The English catalog is installed");
        assert!(events.iter().any(|e| matches!(e, Event::Text { thought: true, text } if text == note)), "{events:?}");
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason.is_empty()), "{events:?}");
        let asked: Vec<String> = seen.lock().unwrap().last().unwrap()["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "user")
            .map(|m| m["content"].to_string())
            .collect();
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert!(asked[0].contains("two") && asked[1].contains("three"), "the oldest turn went: {asked:?}");
        // Too long on its own: nothing older goes on dropping, and the message says what to do.
        b.prompt(&[PromptPart::Text("huge".into())]);
        let events = wait_for_turn(&mut b);
        let hint = tr!("ui.agent_chat_context_full_new_chat");
        assert!(events.iter().any(|e| matches!(e, Event::Error(e) if e.starts_with("HTTP 400") && e.ends_with(hint))), "{events:?}");
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason == "error"), "{events:?}");
        assert!(context_full("HTTP 413: too large") && !context_full("HTTP 400 (unknown model)") && !context_full("HTTP 500 (context window)"));
        assert!(context_full("HTTP 400: input length and `max_tokens` exceed context limit: 198000 + 8192 > 200000"));
        assert!(context_full("HTTP 400 (max_tokens must be at least 1)"));
        assert!(context_full("HTTP 400 (max_tokens must be at least 1, got -42)"));
        assert!(context_full("HTTP 400 (max_completion_tokens must be at least 1)"));
        assert!(!context_full("HTTP 500 (max_tokens must be at least 1)"));
        assert!(!context_full("HTTP 400 (max_tokens must be an integer)"));
        // A retry in the middle of a turn keeps that turn's reasoning: only finished turns lose it.
        let thinking = json!({"type": "thinking", "thinking": "plan", "signature": "s"});
        let mut history = vec![
            json!({"role": "user", "content": "one"}),
            json!({"role": "assistant", "content": [thinking.clone(), {"type": "text", "text": "ok"}]}),
            json!({"role": "user", "content": "two"}),
            json!({"role": "assistant", "content": [thinking.clone(), {"type": "tool_use", "id": "t", "name": "x", "input": {}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": "done"}]}),
        ];
        drop_finished_thinking(&mut history);
        assert_eq!(history[1]["content"], json!([{"type": "text", "text": "ok"}]), "a finished turn loses its reasoning");
        assert_eq!(history[3]["content"][0], thinking, "the turn under way keeps its reasoning");
        b.shutdown(true);
    }

    /// New chat resets the model's history to the system note: the next request carries nothing
    /// of the conversation before it. The note carries the custom instructions set for each
    /// conversation (#8220): the first one's, then none after they were cleared.
    #[test]
    fn a_new_chat_resets_the_history_to_the_system_note() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        let run = |b: &mut ApiBackend, f: &dyn Fn(&mut ApiBackend), want: usize| {
            f(b);
            let mut events = Vec::new();
            let start = std::time::Instant::now();
            while events.iter().filter(|e| matches!(e, Event::TurnEnded { .. } | Event::Ready { .. })).count() < want
                && start.elapsed() < Duration::from_secs(10)
            {
                events.extend(b.poll());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        b.set_instructions("Use M3 screws.");
        run(&mut b, &|b| b.prompt(&[PromptPart::Text("one".into())]), 2);
        b.set_instructions("");
        run(&mut b, &|b| b.new_session(), 1);
        run(&mut b, &|b| b.prompt(&[PromptPart::Text("two".into())]), 1);
        let sent = seen.lock().unwrap();
        assert_eq!(sent[0]["messages"][0]["content"], super::super::acp::system_note("Use M3 screws."));
        let roles: Vec<&str> = sent[1]["messages"].as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap_or("")).collect();
        assert_eq!(roles, ["system", "user"]);
        assert_eq!(sent[1]["messages"][0]["content"], super::super::acp::SYSTEM_NOTE);
        assert_eq!(sent[1]["messages"][1]["content"], "two");
        b.shutdown(true);
    }

    /// The endpoint's `/models` fills the picker (with the current model first if it is not
    /// listed), and choosing one changes the model of the next request.
    #[test]
    fn the_endpoint_lists_models_and_a_choice_changes_the_next_request() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                assert!(r.url.ends_with("/models"));
                return Ok((200, json!({"data": [{"id": "big"}, {"id": "small"}]}).to_string().into_bytes()));
            }
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "local".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        let mut events = Vec::new();
        let start = std::time::Instant::now();
        while !events.iter().any(|e| matches!(e, Event::Models { .. })) && start.elapsed() < Duration::from_secs(10) {
            events.extend(b.poll());
            std::thread::sleep(Duration::from_millis(10));
        }
        let Some(Event::Models { current, available }) = events.iter().find(|e| matches!(e, Event::Models { .. })) else { panic!("{events:?}") };
        assert_eq!(current, "local");
        assert_eq!(available.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["local", "big", "small"]);
        assert!(events.iter().any(|e| matches!(e, Event::ModelsNote(None))), "{events:?}");
        b.set_model("big");
        b.prompt(&[PromptPart::Text("hi".into())]);
        wait_for_seen(&seen);
        assert_eq!(seen.lock().unwrap()[0]["model"], "big");
        b.shutdown(true);
    }

    #[test]
    fn endpoint_turns_send_only_supported_service_tier_overrides() {
        for (base_url, openai_responses, expected) in [
            ("http://localhost:1/v1", true, [None, Some("fast"), Some("ultrafast"), None]),
            ("https://api.openai.com/v1", false, [None, Some("fast"), Some("fast"), None]),
            ("http://localhost:1/v1", false, [None, None, None, None]),
        ] {
            let (sent, requests) = channel();
            let http: HttpFn = Arc::new(move |request| {
                let reply = if request.method == "GET" {
                    json!({"data": [{"id": "model"}]})
                } else {
                    let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
                    sent.send((request.url.clone(), body.get("service_tier").cloned())).unwrap();
                    if openai_responses {
                        json!({"status": "completed", "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Done"}]}]})
                    } else {
                        json!({"choices": [{"message": {"role": "assistant", "content": "Done"}}]})
                    }
                };
                Ok((200, reply.to_string().into_bytes()))
            });
            let cfg = ApiConfig {
                name: "Test".into(),
                protocol: Protocol::OpenAi,
                base_url: base_url.into(),
                model: "model".into(),
                key: None,
                allow_insecure_http: false,
                http,
                http_stream: None,
                request_timeout_s: 300,
                reasoning_effort: String::new(),
                openai_responses,
            };
            let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
            let mut backend = ApiBackend::start(cfg, ctx).unwrap();
            let selections = [None, Some(ServiceTier::Fast), Some(ServiceTier::Ultrafast), Some(ServiceTier::Default)];
            let path = if openai_responses { "responses" } else { "chat/completions" };
            for (selection, expected) in selections.into_iter().zip(expected) {
                if let Some(selection) = selection {
                    backend.set_service_tier(selection);
                }
                backend.prompt(&[PromptPart::Text("hi".into())]);
                let (url, actual) = requests.recv_timeout(Duration::from_secs(10)).unwrap();
                assert_eq!(url, format!("{base_url}/{path}"));
                assert_eq!(actual, expected.map(Value::from));
            }
            backend.shutdown(true);
        }
    }

    #[test]
    fn a_model_rejecting_ultrafast_reports_why_and_can_retry_with_fast() {
        let detail = "The model 'gpt-4.1' does not support the 'ultrafast' service tier.";
        let refused = json!({"error": {"message": detail, "type": "invalid_request_error", "param": "service_tier", "code": "unsupported_value"}});
        let accepted = json!({
            "status": "completed",
            "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Done"}]}]
        });
        let (mut worker, requests) = scripted_worker(vec![(400, refused), (200, accepted)]);
        let (events, replies) = channel();
        worker.events = events;
        worker.cfg.openai_responses = true;
        worker.cfg.model = "gpt-4.1".into();
        worker.service_tier = ServiceTier::Ultrafast;

        let prompt = vec![PromptPart::Text("Try the model.".into())];
        worker.turn(prompt.clone());
        let reported: Vec<_> = replies.try_iter().collect();
        assert!(reported.iter().any(|event| matches!(event, Event::Error(message) if message == &format!("HTTP 400 ({detail})"))));
        assert!(matches!(reported.last(), Some(Event::TurnEnded { reason }) if reason == "error"));
        assert_eq!(requests.lock().unwrap().len(), 1);

        worker.service_tier = ServiceTier::Fast;
        worker.turn(prompt);
        let reported: Vec<_> = replies.try_iter().collect();
        assert!(reported.iter().any(|event| matches!(event, Event::Text { text, .. } if text == "Done")));
        assert!(matches!(reported.last(), Some(Event::TurnEnded { reason }) if reason.is_empty()));
        let requests = requests.lock().unwrap();
        let tiers: Vec<_> = requests.iter().map(|body| body["service_tier"].as_str()).collect();
        assert_eq!(tiers, [Some("ultrafast"), Some("fast")]);
    }

    /// Go models route by family; the preset's base stays one URL for all of them.
    /// Covers every model the public list returned, so each picks its protocol
    /// at once instead of burning fallback requests on the first turn.
    #[test]
    fn go_models_route_to_their_protocol() {
        for model in [
            "deepseek-v4.1-flash",
            "deepseek-v4-pro",
            "glm-5.1",
            "glm-5.2",
            "glm-5.3",
            "glm-5.3-flash",
            "hy3",
            "hy4-preview",
            "kimi-k2.6",
            "kimi-k2.7-code",
            "kimi-k3",
            "kimi-k3.1-pro",
            "longcat-2.0",
            "mimo-v2.5",
            "mimo-v2.5-pro",
            "mimo-v2.6-flash",
            "mimo-v2.6-pro",
            // minimax-m3.1-flash-free is chat/completions per the Go docs, not messages.
            "minimax-m3.1-flash",
            "minimax-m3.1-flash-free",
            "omen-alpha",
            "step-5-preview",
            "beam-free",
            "something-new",
        ] {
            assert_eq!(go_protocol(model), GoProtocol::Chat, "{model}");
        }
        for model in ["grok-4.6", "grok-4.7", "gpt-6-luna", "gpt-5.6-luna", "muse-spark-1.3-contributor", "muse-spark-1.2-contributor"] {
            assert_eq!(go_protocol(model), GoProtocol::Responses, "{model}");
        }
        for model in [
            "claude-haiku-5-5",
            "minimax-m2.5",
            "minimax-m2.7",
            "minimax-m3",
            "qwen3.6-plus",
            "qwen3.7-max",
            "qwen3.7-plus",
            "qwen3.8-max",
            "qwen3.8-flash",
        ] {
            assert_eq!(go_protocol(model), GoProtocol::Messages, "{model}");
        }
        assert_eq!(go_protocol("gemini-4-argon-contributor"), GoProtocol::Gemini);
        let gemini = go_url("gemini-4-argon-contributor", GoProtocol::Gemini);
        assert!(gemini.starts_with("https://opencode.ai/inference/go/") && gemini.contains("gemini-4-argon-contributor"), "{gemini}");
        assert_eq!(go_url("muse-spark-1.3-contributor", GoProtocol::Responses), "https://opencode.ai/inference/go/openai/v1/responses");
    }

    fn go_cfg(model: &str, http: HttpFn) -> ApiConfig {
        ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "https://opencode.ai/inference/go/v1".into(),
            model: model.into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        }
    }

    fn go_ctx() -> StartContext {
        StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) }
    }

    /// Wait until a scripted endpoint saw a request (ten seconds at most).
    fn wait_for_seen<T>(seen: &std::sync::Mutex<Vec<T>>) {
        for _ in 0..1000 {
            if !seen.lock().unwrap().is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Poll a scripted backend until its turn ends (ten seconds at most).
    fn wait_for_turn(b: &mut ApiBackend) -> Vec<Event> {
        let mut events = Vec::new();
        let start = std::time::Instant::now();
        while !events.iter().any(|e| matches!(e, Event::TurnEnded { .. })) && start.elapsed() < Duration::from_secs(10) {
            events.extend(b.poll());
            std::thread::sleep(Duration::from_millis(10));
        }
        events
    }

    /// Go Chat streams SSE on the Go endpoint: reasoning deltas arrive as thought
    /// text, and the request keeps the Go URL, session header, stream flag and usage option.
    #[test]
    fn go_chat_streams_reasoning_as_thought_text() {
        use super::super::backend::HttpStreamResponse;
        let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(|r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            Err("plain request not expected".into())
        });
        let http_stream: HttpStreamFn = Arc::new(move |r: &HttpRequest, on_line: &mut dyn FnMut(&str) -> bool| {
            log.lock().unwrap().push(r.clone());
            let lines = [
                r#"data: {"choices":[{"delta":{"reasoning_content":"Check "}}]}"#,
                "",
                r#"data: {"choices":[{"delta":{"reasoning_content":"size."}}]}"#,
                "",
                r#"data: {"choices":[{"delta":{"content":"Done."}}]}"#,
                "",
                "data: [DONE]",
                "",
            ];
            for line in lines {
                if !on_line(line) {
                    break;
                }
            }
            Ok(HttpStreamResponse { status: 200, content_type: "text/event-stream".into(), streamed: true, body: Vec::new() })
        });
        let mut cfg = go_cfg("deepseek-v4.1-flash", http);
        cfg.http_stream = Some(http_stream);
        let mut b = ApiBackend::start(cfg, go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        let texts: Vec<(bool, String)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Text { thought, text } => Some((*thought, text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec![(true, "Check ".to_string()), (true, "size.".to_string()), (false, "Done.".to_string())]);
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].url, "https://opencode.ai/inference/go/openai/v1/chat/completions");
        assert!(reqs[0].headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("x-opencode-session") && !v.is_empty()));
        assert!(reqs[0].headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("accept") && v.contains("text/event-stream")));
        let body: Value = serde_json::from_slice(reqs[0].body.as_deref().unwrap_or(b"null")).unwrap();
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"]["include_usage"], true);
        drop(reqs);
        b.shutdown(true);
    }

    /// A host whose stream returns a plain JSON answer still shows Go Chat's reasoning.
    #[test]
    fn go_chat_streaming_json_fallback_shows_reasoning() {
        use super::super::backend::HttpStreamResponse;
        let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(|r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            Err("plain request not expected".into())
        });
        let http_stream: HttpStreamFn = Arc::new(move |r: &HttpRequest, _on_line: &mut dyn FnMut(&str) -> bool| {
            log.lock().unwrap().push(r.clone());
            let body = json!({"choices": [{"message": {
                "role": "assistant",
                "content": "Done.",
                "reasoning_content": "Check size.",
            }}]});
            Ok(HttpStreamResponse { status: 200, content_type: "application/json".into(), streamed: false, body: body.to_string().into_bytes() })
        });
        let mut cfg = go_cfg("deepseek-v4.1-flash", http);
        cfg.http_stream = Some(http_stream);
        let mut b = ApiBackend::start(cfg, go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        let texts: Vec<(bool, String)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Text { thought, text } => Some((*thought, text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec![(true, "Check size.".to_string()), (false, "Done.".to_string())]);
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        let body: Value = serde_json::from_slice(reqs[0].body.as_deref().unwrap_or(b"null")).unwrap();
        assert_eq!(body["stream"], true);
        drop(reqs);
        b.shutdown(true);
    }

    /// Without a streaming transport, a Go Chat JSON reply shows its reasoning too.
    #[test]
    fn go_chat_plain_reply_shows_reasoning() {
        let http: HttpFn = Arc::new(|r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            Ok((
                200,
                json!({"choices": [{"message": {
                    "role": "assistant",
                    "content": "Done.",
                    "reasoning_content": "Check size.",
                }}]})
                .to_string()
                .into_bytes(),
            ))
        });
        let mut b = ApiBackend::start(go_cfg("deepseek-v4.1-flash", http), go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        let texts: Vec<(bool, String)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Text { thought, text } => Some((*thought, text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec![(true, "Check size.".to_string()), (false, "Done.".to_string())]);
        b.shutdown(true);
    }

    /// Every Go protocol carries the session header; other endpoints see none.
    #[test]
    fn go_session_header_goes_on_every_protocol() {
        for model in ["mimo-v2.6-flash", "muse-spark-1.3-contributor", "claude-haiku-5-5", "gemini-4-argon-contributor"] {
            let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
            let log = seen.clone();
            let http: HttpFn = Arc::new(move |r: &HttpRequest| {
                if r.method == "GET" {
                    return Ok((200, b"{\"data\":[]}".to_vec()));
                }
                log.lock().unwrap().push(r.clone());
                Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()))
            });
            let mut b = ApiBackend::start(go_cfg(model, http), go_ctx()).unwrap();
            b.prompt(&[PromptPart::Text("hi".into())]);
            wait_for_seen(&seen);
            let reqs = seen.lock().unwrap();
            assert!(!reqs.is_empty(), "{model}: no request sent");
            assert!(
                reqs.iter().all(|r| r.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("x-opencode-session"))),
                "{model}: every request needs x-opencode-session"
            );
            // Go speaks Bearer on every path, and Messages takes the version header too.
            assert!(reqs.iter().all(|r| r.headers.iter().any(|(n, v)| n == "Content-Type" && v == "application/json")));
            drop(reqs);
            b.shutdown(true);
        }
        // A non-Go endpoint with a Go-looking model name still sends no session header.
        let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            log.lock().unwrap().push(r.clone());
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "https://api.openai.com/v1".into(),
            model: "muse-spark-1.3-contributor".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let mut b = ApiBackend::start(cfg, go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        wait_for_seen(&seen);
        let reqs = seen.lock().unwrap();
        assert!(reqs.iter().all(|r| r.headers.iter().all(|(name, _)| !name.eq_ignore_ascii_case("x-opencode-session"))));
        drop(reqs);
        b.shutdown(true);
    }

    /// The session ID is stable within a chat and fresh after New Chat.
    #[test]
    fn go_session_is_stable_within_a_chat() {
        let sessions = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = sessions.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            let id = r.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("x-opencode-session")).map(|(_, v)| v.clone()).unwrap_or_default();
            log.lock().unwrap().push(id);
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()))
        });
        let mut b = ApiBackend::start(go_cfg("mimo-v2.6-flash", http), go_ctx()).unwrap();
        let run = |b: &mut ApiBackend, f: &dyn Fn(&mut ApiBackend), want: usize| {
            f(b);
            let mut events = Vec::new();
            let start = std::time::Instant::now();
            while events.iter().filter(|e| matches!(e, Event::TurnEnded { .. } | Event::Ready { .. })).count() < want
                && start.elapsed() < Duration::from_secs(10)
            {
                events.extend(b.poll());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        run(&mut b, &|b| b.prompt(&[PromptPart::Text("one".into())]), 2);
        run(&mut b, &|b| b.prompt(&[PromptPart::Text("still one".into())]), 1);
        run(&mut b, &|b| b.new_session(), 1);
        run(&mut b, &|b| b.prompt(&[PromptPart::Text("two".into())]), 1);
        let ids = sessions.lock().unwrap();
        assert_eq!(ids.len(), 3);
        assert!(!ids[0].is_empty(), "every model request needs x-opencode-session");
        assert_eq!(ids[0], ids[1], "same conversation keeps its session ID");
        assert_ne!(ids[1], ids[2], "New Chat gets a fresh session ID");
        drop(ids);
        b.shutdown(true);
    }

    /// Non-chat Go answers parse into the loop's Reply with OpenAI-shaped history.
    #[test]
    fn go_replies_parse_into_openai_shaped_history() {
        let r = go_responses_reply(&json!({"output": [
            {"type": "reasoning", "summary": []},
            {"type": "message", "content": [{"type": "output_text", "text": "Mea"}, {"type": "output_text", "text": "suring."}]},
            {"type": "function_call", "call_id": "c1", "name": "measure", "arguments": "{}"},
        ]}));
        assert_eq!(r.text, [(false, "Measuring.".to_string())]);
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.calls[0].name, "measure");
        assert_eq!(r.assistant["tool_calls"][0]["id"], "c1");
        let m = go_messages_reply(&json!({"content": [
            {"type": "text", "text": "Hi."},
            {"type": "tool_use", "id": "t1", "name": "batch", "input": {"commands": []}},
        ]}));
        assert_eq!(m.text, [(false, "Hi.".to_string())]);
        assert_eq!(m.calls[0].id, "t1");
        assert_eq!(m.calls[0].arguments.as_ref().unwrap(), &json!({"commands": []}));
        assert_eq!(m.assistant["tool_calls"][0]["function"]["arguments"], "{\"commands\":[]}");
        let g = go_gemini_reply(&json!({"candidates": [{"content": {"parts": [
            {"text": "Done."},
            {"functionCall": {"name": "measure", "args": {}}},
        ]}}]}));
        assert_eq!(g.text, [(false, "Done.".to_string())]);
        assert_eq!(g.calls[0].name, "measure");
        assert_eq!(g.assistant["role"], "assistant");
        // Empty answers end the turn instead of breaking it.
        for (protocol, v) in [
            (GoProtocol::Responses, json!({"output": []})),
            (GoProtocol::Messages, json!({"content": []})),
            (GoProtocol::Gemini, json!({"candidates": []})),
        ] {
            let n = Worker::go_reply(protocol, &v);
            assert!(n.text.is_empty() && n.calls.is_empty(), "{v}");
            assert!(n.assistant.get("tool_calls").is_none(), "{v}");
        }
    }

    /// Gemini's thought signature survives the round trip: the next request
    /// replays exactly the signature the answer carried (Gemini 3 rejects the
    /// tool round without it).
    #[test]
    fn go_gemini_signatures_replay_on_the_next_request() {
        let answer = json!({"candidates": [{"content": {"parts": [
            {"functionCall": {"name": "measure", "args": {}}, "thoughtSignature": "sig-1"},
        ]}}]});
        let reply = go_gemini_reply(&answer);
        assert_eq!(reply.calls.len(), 1);
        let mut sigs = std::collections::HashMap::new();
        for (call, sig) in reply.calls.iter().zip(go_gemini_signatures(&answer)) {
            if let Some(s) = sig {
                sigs.insert(call.id.clone(), s);
            }
        }
        let contents = go_gemini_contents(&[reply.assistant], &sigs);
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["role"], "model");
        assert_eq!(contents[0]["parts"][0]["functionCall"]["name"], "measure");
        assert_eq!(contents[0]["parts"][0]["thoughtSignature"], "sig-1");
    }

    /// Two Gemini tool rounds never share a call id, so an old tool result
    /// keeps the name of the function it answered.
    #[test]
    fn go_gemini_call_ids_are_unique_across_rounds() {
        let first = go_gemini_reply(&json!({"candidates": [{"content": {"parts": [
            {"functionCall": {"name": "measure", "args": {}}},
        ]}}]}));
        let second = go_gemini_reply(&json!({"candidates": [{"content": {"parts": [
            {"functionCall": {"name": "batch", "args": {}}},
        ]}}]}));
        assert_ne!(first.calls[0].id, second.calls[0].id, "reused ids answer old results with the newest name");
        let history = vec![
            first.assistant.clone(),
            json!({"role": "tool", "tool_call_id": first.calls[0].id, "content": "1mm"}),
            second.assistant.clone(),
            json!({"role": "tool", "tool_call_id": second.calls[0].id, "content": "ok"}),
        ];
        let contents = go_gemini_contents(&history, &std::collections::HashMap::new());
        assert_eq!(contents[1]["parts"][0]["functionResponse"]["name"], "measure");
        assert_eq!(contents[3]["parts"][0]["functionResponse"]["name"], "batch");
    }

    /// A Chat answer keeps the thinking fields the endpoint sent, so the next
    /// tool request replays them (Kimi K3 needs its reasoning back); only the
    /// streaming-only `index` members are dropped.
    #[test]
    fn openai_replies_keep_reasoning_fields_for_replay() {
        let r = openai_reply(&json!({"choices": [{"message": {
            "role": "assistant",
            "content": "Measuring.",
            "reasoning_content": "pick the tool",
            "reasoning_details": [{"type": "reasoning.text", "text": "pick", "index": 0}],
            "refusal": null,
            "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "measure", "arguments": "{}"}}],
        }}]}));
        assert_eq!(r.assistant["reasoning_content"], "pick the tool");
        assert_eq!(r.assistant["reasoning_details"][0]["text"], "pick");
        assert!(r.assistant["reasoning_details"][0].get("index").is_none());
        assert!(r.assistant.get("refusal").is_none(), "null fields stay out");
        assert_eq!(r.calls.len(), 1);
    }

    /// The model list and connection test are plain GETs: no session header.
    /// Conversation (POST) requests carry it instead (see the session tests).
    #[test]
    fn go_model_list_sends_no_session_header() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            log.lock().unwrap().push(r.clone());
            Ok((200, b"{\"data\":[{\"id\":\"kimi-k3\"}]}".to_vec()))
        });
        let listed = model_list(&http, "https://opencode.ai/inference/go/v1", None, false).unwrap();
        assert_eq!(listed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["kimi-k3"]);
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method, "GET");
        assert_eq!(reqs[0].url, "https://opencode.ai/inference/go/v1/models");
        assert!(reqs[0].headers.iter().all(|(name, _)| !name.eq_ignore_ascii_case("x-opencode-session")));
        drop(reqs);
    }

    /// OpenAI-shaped history converts per Go protocol: system handling, merged
    /// tool answers, output_text for Responses, id-to-name for Gemini.
    #[test]
    fn go_history_converts_for_each_protocol() {
        let history = vec![
            json!({"role": "user", "content": "measure it"}),
            json!({"role": "assistant", "content": "On it.", "tool_calls": [
                {"id": "c1", "type": "function", "function": {"name": "measure", "arguments": "{}"}},
                {"id": "c2", "type": "function", "function": {"name": "batch", "arguments": "{\"commands\":[]}"}},
            ]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "1mm"}),
            json!({"role": "tool", "tool_call_id": "c2", "content": "ok"}),
        ];
        let messages = go_anthropic_messages(&history);
        let roles: Vec<&str> = messages.iter().map(|m| m["role"].as_str().unwrap_or("")).collect();
        assert_eq!(roles, ["user", "assistant", "user"], "{messages:?}");
        assert_eq!(messages[2]["content"].as_array().unwrap().len(), 2, "both tool answers in one message");
        assert_eq!(messages[1]["content"][1]["type"], "tool_use");
        let input = responses_input("sys", &history);
        assert_eq!(input[0]["type"], "message");
        assert!(input.iter().any(|i| i["type"] == "function_call"), "{input:?}");
        assert!(input.iter().any(|i| i["type"] == "function_call_output" && i["output"] == "1mm"), "{input:?}");
        assert!(
            input.iter().any(|i| i["role"] == "assistant"
                && i.get("content").and_then(Value::as_array).is_some_and(|c| c.iter().any(|p| p["type"] == "output_text"))),
            "{input:?}"
        );
        let contents = go_gemini_contents(&history, &std::collections::HashMap::new());
        let groles: Vec<&str> = contents.iter().map(|m| m["role"].as_str().unwrap_or("")).collect();
        assert_eq!(groles, ["user", "model", "user"], "{contents:?}");
        assert_eq!(contents[2]["parts"][0]["functionResponse"]["name"], "measure");
        // Each Go protocol posts its own URL and body shape.
        for (model, want_url) in [
            ("muse-spark-1.3-contributor", "https://opencode.ai/inference/go/openai/v1/responses"),
            ("claude-haiku-5-5", "https://opencode.ai/inference/go/anthropic/v1/messages"),
            ("gemini-4-argon-contributor", "https://opencode.ai/inference/go/google/v1beta/models/gemini-4-argon-contributor:generateContent"),
            ("mimo-v2.6-flash", "https://opencode.ai/inference/go/openai/v1/chat/completions"),
        ] {
            let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
            let log = seen.clone();
            let http: HttpFn = Arc::new(move |r: &HttpRequest| {
                if r.method == "GET" {
                    return Ok((200, b"{\"data\":[]}".to_vec()));
                }
                log.lock().unwrap().push(r.clone());
                Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).to_string().into_bytes()))
            });
            let mut b = ApiBackend::start(go_cfg(model, http), go_ctx()).unwrap();
            b.prompt(&[PromptPart::Text("hi".into())]);
            wait_for_seen(&seen);
            let reqs = seen.lock().unwrap();
            assert_eq!(reqs[0].url, want_url, "{model}");
            let body: Value = serde_json::from_slice(reqs[0].body.as_deref().unwrap_or(b"null")).unwrap();
            assert!(body.get("tools").is_none(), "{model}: no MCP tools in this session, none sent");
            drop(reqs);
            b.shutdown(true);
        }
    }

    /// A Go model the map does not know falls through protocols on the gateway's
    /// mismatch wording; other refusals stop at once, on one request.
    #[test]
    fn go_unknown_models_fall_through_protocols() {
        let urls = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = urls.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            log.lock().unwrap().push(r.url.clone());
            if r.url.ends_with("/chat/completions") {
                return Ok((
                    400,
                    json!({"error": {"message": "Model something-new does not support this protocol. Use /responses."}}).to_string().into_bytes(),
                ));
            }
            Ok((200, json!({"output": [{"type": "message", "content": [{"type": "output_text", "text": "Hi."}]}]}).to_string().into_bytes()))
        });
        let mut b = ApiBackend::start(go_cfg("something-new", http), go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Hi.")), "{events:?}");
        let tried = urls.lock().unwrap();
        assert_eq!(tried.len(), 2, "{tried:?}");
        assert!(tried[0].ends_with("/chat/completions") && tried[1].ends_with("/responses"), "{tried:?}");
        drop(tried);
        b.shutdown(true);
        // Other refusals never cascade: one request, then the error.
        let seen = Arc::new(std::sync::Mutex::new(0_usize));
        let count = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            *count.lock().unwrap() += 1;
            Ok((400, json!({"error": {"message": "context length exceeded"}}).to_string().into_bytes()))
        });
        let mut b = ApiBackend::start(go_cfg("mimo-v2.6-flash", http), go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        assert_eq!(*seen.lock().unwrap(), 1);
        assert!(events.iter().any(|e| matches!(e, Event::Error(_))), "{events:?}");
        b.shutdown(true);
    }

    /// A Go per-path credential refusal falls through; a non-Go 401 never does.
    #[test]
    fn go_credential_refusals_fall_through() {
        let urls = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = urls.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            log.lock().unwrap().push(r.url.clone());
            if r.url.ends_with("/messages") {
                return Ok((401, json!({"error": {"message": "Upstream request failed: Go requires a credential"}}).to_string().into_bytes()));
            }
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "Hi."}}]}).to_string().into_bytes()))
        });
        let mut b = ApiBackend::start(go_cfg("qwen3.8-max", http), go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Hi.")), "{events:?}");
        let tried = urls.lock().unwrap();
        assert!(tried.len() >= 2 && tried[0].ends_with("/messages"), "{tried:?}");
        drop(tried);
        b.shutdown(true);
        // A non-Go 401 never cascades: one request, then the error.
        let seen = Arc::new(std::sync::Mutex::new(0_usize));
        let count = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            *count.lock().unwrap() += 1;
            Ok((401, json!({"error": {"message": "bad key"}}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let mut b = ApiBackend::start(cfg, go_ctx()).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        assert_eq!(*seen.lock().unwrap(), 1);
        assert!(events.iter().any(|e| matches!(e, Event::Error(_))), "{events:?}");
        b.shutdown(true);
    }

    /// Gemini takes a minimal schema subset: unknown keywords are dropped,
    /// non-object nodes become plain strings, parameters stay objects.
    #[test]
    fn go_gemini_schemas_are_reduced_to_the_supported_subset() {
        let schema = json!({
            "type": "object",
            "additionalProperties": false,
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "properties": {
                "commands": {"type": "array", "additionalProperties": true, "items": {"type": "string", "default": "x"}},
                "filter": {"description": "q"},
                "bad": [1, 2],
            },
            "required": ["commands"],
        });
        let clean = go_gemini_schema(&schema);
        assert_eq!(clean["type"], "object");
        assert!(clean.get("additionalProperties").is_none() && clean.get("$schema").is_none(), "{clean}");
        assert_eq!(clean.pointer("/properties/commands/type"), Some(&json!("array")));
        assert!(clean.pointer("/properties/commands/additionalProperties").is_none(), "{clean}");
        assert_eq!(clean.pointer("/properties/commands/items"), Some(&json!({"type": "string"})), "{clean}");
        assert_eq!(clean.pointer("/properties/filter/type"), Some(&json!("string")));
        assert_eq!(clean.pointer("/properties/bad/type"), Some(&json!("string")));
        assert_eq!(clean["required"], json!(["commands"]));
        let tools = go_gemini_tools(&[json!({"type": "function", "function": {"name": "batch", "parameters": schema}})]);
        assert!(tools[0].pointer("/parameters/additionalProperties").is_none(), "{tools:?}");
    }

    /// An endpoint that refuses the listing still shows the configured model, and says why first.
    #[test]
    fn a_refused_listing_keeps_the_configured_model_and_says_why() {
        let http: HttpFn = Arc::new(|r: &HttpRequest| {
            assert_eq!(r.method, "GET");
            Ok((401, json!({"error": {"message": "No auth credentials"}}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "local".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        let mut events = Vec::new();
        let start = std::time::Instant::now();
        while !events.iter().any(|e| matches!(e, Event::Models { .. })) && start.elapsed() < Duration::from_secs(10) {
            events.extend(b.poll());
            std::thread::sleep(Duration::from_millis(10));
        }
        let listing: Vec<&Event> = events.iter().filter(|e| matches!(e, Event::Models { .. } | Event::ModelsNote(_))).collect();
        let [Event::ModelsNote(Some(note)), Event::Models { current, available }] = listing[..] else { panic!("{events:?}") };
        assert!(note.contains("No auth credentials"), "{note}");
        assert_eq!(current, "local");
        assert_eq!(available.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["local"]);
        b.shutdown(true);
    }

    /// OpenRouter's shape: the name is the description, whatever else an entry holds is ignored, an
    /// id that could not be sent back is left out, and the list stays within its caps.
    #[test]
    fn a_listing_keeps_the_names_and_stays_within_its_caps() {
        crate::i18n::install();
        let mut data = vec![
            json!({"id": "openai/gpt-x", "name": "OpenAI: GPT X", "description": "Long text", "supported_parameters": ["tools"]}),
            json!({"id": "same", "name": "same", "display_name": "Same One"}),
            json!({"id": "long", "name": "n".repeat(MODEL_NAME_CAP + 10), "display_name": "d".repeat(MODEL_NAME_CAP + 10)}),
            json!({"id": "x".repeat(super::super::MODEL_ID_CAP + 1)}),
            json!({"id": "bell\u{7}"}),
            json!({"id": ""}),
            json!({"id": 7}),
            json!({"name": "no id"}),
        ];
        data.extend((0..MODEL_LIST_CAP + 500).map(|i| json!({"id": format!("m{i}")})));
        let body = json!({"data": data}).to_string().into_bytes();
        let http: HttpFn = Arc::new(move |_: &HttpRequest| Ok((200, body.clone())));
        let list = model_list(&http, "https://openrouter.ai/api/v1", None, false).unwrap();
        assert_eq!(list.len(), MODEL_LIST_CAP);
        let [first, same, long, next] = &list[..4] else { panic!("{}", list.len()) };
        assert_eq!((first.id.as_str(), first.name.as_str(), first.description.as_str()), ("openai/gpt-x", "openai/gpt-x", "OpenAI: GPT X"));
        assert_eq!((same.id.as_str(), same.description.as_str()), ("same", ""));
        assert_eq!(long.description.chars().count(), MODEL_NAME_CAP);
        assert_eq!(next.id, "m0");
        let list = anthropic_model_list(&http, "https://openrouter.ai/api/v1", None).unwrap();
        assert_eq!(list.len(), MODEL_LIST_CAP);
        let [first, same, long] = &list[..3] else { panic!("{}", list.len()) };
        assert_eq!(first.name, "openai/gpt-x");
        assert_eq!(same.name, "Same One");
        assert_eq!(long.name.chars().count(), MODEL_NAME_CAP);
        assert!(test_endpoint(&http, "https://openrouter.ai/api/v1", None, "openai/gpt-x", false).unwrap().contains(&MODEL_LIST_CAP.to_string()));
    }

    /// #20006: AI/ML API lists one row per API a model answers, naming it in `type`, so a model is
    /// there several times beside image, video, speech and embedding models. A recorded sample of
    /// that listing (`tests/fixtures/aimlapi-models.json`: 15 rows, 8 ids, 3 of them chat models)
    /// gives the picker the 3 chat models, once each, in the order they are first listed.
    #[test]
    fn a_listing_with_api_types_keeps_only_chat_models_once() {
        crate::i18n::install();
        let body = include_bytes!("../../tests/fixtures/aimlapi-models.json").to_vec();
        let rows: Value = serde_json::from_slice(&body).unwrap();
        let rows = rows["data"].as_array().unwrap();
        let ids: std::collections::HashSet<&str> = rows.iter().filter_map(|r| r["id"].as_str()).collect();
        assert_eq!((rows.len(), ids.len()), (15, 8), "the sample as recorded");
        let http: HttpFn = Arc::new(move |_: &HttpRequest| Ok((200, body.clone())));
        let chat = ["radixark/daisyrose-27b", "mistralai/pixtral-large-2502", "anthropic/claude-fable-5-2"];
        let list = model_list(&http, "https://api.aimlapi.com/v1", Some("k"), false).unwrap();
        assert_eq!(list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), chat);
        let list = anthropic_model_list(&http, "https://api.aimlapi.com/v1", Some("k")).unwrap();
        assert_eq!(list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), chat);
        let video = test_endpoint(&http, "https://api.aimlapi.com/v1", Some("k"), "heygen/avatar-6", false).unwrap();
        assert_eq!(video, tr!("ui.ai_test_no_model", count = "3", model = "heygen/avatar-6"));
    }

    /// A listing without `type`, or with a bare word there (Anthropic's `"type": "model"`), is
    /// listed as before: every row, in its order.
    #[test]
    fn a_listing_without_api_types_is_unchanged() {
        crate::i18n::install();
        for rows in [
            json!([{"id": "gpt-x"}, {"id": "text-embedding-x"}, {"id": "image-x", "name": "Image X"}]),
            json!([{"id": "gpt-x", "type": "model"}, {"id": "text-embedding-x", "type": "model"}, {"id": "image-x", "type": "model", "name": "Image X"}]),
        ] {
            let body = json!({"data": rows}).to_string().into_bytes();
            let http: HttpFn = Arc::new(move |_: &HttpRequest| Ok((200, body.clone())));
            let list = model_list(&http, "https://api.openai.com/v1", None, false).unwrap();
            assert_eq!(
                list.iter().map(|m| (m.id.as_str(), m.description.as_str())).collect::<Vec<_>>(),
                [("gpt-x", ""), ("text-embedding-x", ""), ("image-x", "Image X")]
            );
        }
    }

    /// A 200 that is no model list (a web page where the endpoint should be) is an error, so the
    /// picker says why and asks again later; a list with nothing in it is a list.
    #[test]
    fn an_answer_that_is_no_model_list_is_an_error() {
        let expected = solidcraft_ui_text::tr_by_id("ui.agent_chat_models_not_a_list").to_string();
        let page: HttpFn = Arc::new(|_: &HttpRequest| Ok((200, b"<!doctype html><html><body>Control UI</body></html>".to_vec())));
        assert_eq!(model_list(&page, "http://localhost:18789/v1", None, false).unwrap_err(), expected);
        assert_eq!(anthropic_model_list(&page, "http://localhost:18789/v1", None).unwrap_err(), expected);
        assert_eq!(test_endpoint(&page, "http://localhost:18789/v1", None, "", false).unwrap_err(), expected);
        let object: HttpFn = Arc::new(|_: &HttpRequest| Ok((200, json!({"object": "list"}).to_string().into_bytes())));
        assert_eq!(model_list(&object, "http://localhost:18789/v1", None, false).unwrap_err(), expected);
        let empty: HttpFn = Arc::new(|_: &HttpRequest| Ok((200, json!({"data": []}).to_string().into_bytes())));
        assert!(model_list(&empty, "http://localhost:18789/v1", None, false).unwrap().is_empty());
    }

    #[test]
    fn tool_arguments_are_an_object_or_an_error() {
        assert_eq!(tool_arguments(None), Ok(json!({})));
        assert_eq!(tool_arguments(Some(&json!(""))), Ok(json!({})));
        assert_eq!(tool_arguments(Some(&json!("{\"a\": 1}"))), Ok(json!({"a": 1})));
        assert_eq!(tool_arguments(Some(&json!({"a": 1}))), Ok(json!({"a": 1})));
        for bad in [json!("{command: solid.box"), json!("[1]"), json!("7"), json!(7), json!([1])] {
            assert!(tool_arguments(Some(&bad)).is_err(), "{bad}");
        }
    }

    /// A call with arguments that are not JSON is answered with the reason, not run with `{}`.
    #[test]
    fn a_call_with_broken_arguments_is_not_run() {
        let answers = std::sync::Mutex::new(vec![
            json!({"choices": [{"message": {"role": "assistant", "content": "Sorry."}}]}),
            json!({"choices": [{"message": {"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "batch", "arguments": "{commands: [oops"}}]}}]}),
        ]);
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            Ok((200, answers.lock().unwrap().pop().unwrap_or(json!({})).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        b.prompt(&[PromptPart::Text("go".into())]);
        let events = wait_for_turn(&mut b);
        let failed = events.iter().find_map(|e| match e {
            Event::Tool { status: Some(ToolStatus::Failed), output: Some(o), .. } => Some(o.clone()),
            _ => None,
        });
        assert!(failed.is_some_and(|o| o.contains("Not run") && o.contains("not valid JSON")), "{events:?}");
        // The model was told, in the next request.
        let sent = seen.lock().unwrap();
        let last = sent[1]["messages"].as_array().unwrap().last().unwrap().clone();
        assert!(last["content"].as_str().unwrap_or("").contains("not valid JSON"), "{last}");
        b.shutdown(true);
    }

    #[test]
    fn http_authentication_needs_opt_in_for_tests_models_and_chat() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
        let requests = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            requests.lock().unwrap().push(r.clone());
            let body = if r.method == "GET" {
                json!({"data":[{"id":"m"}]})
            } else {
                json!({"choices":[{"message":{"role":"assistant","content":"Done."}}]})
            };
            Ok((200, body.to_string().into_bytes()))
        });
        assert!(test_endpoint(&http, "http://10.0.0.2:11434/v1", Some("k"), "m", false).is_err());
        assert!(model_list(&http, "http://10.0.0.2:11434/v1", Some("k"), false).is_err());
        let config = |allow_insecure_http, protocol| ApiConfig {
            name: "x".into(),
            protocol,
            base_url: "http://10.0.0.2/v1".into(),
            model: "m".into(),
            allow_insecure_http,
            key: Some("k".into()),
            http: http.clone(),
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let context = || StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        assert!(ApiBackend::start(config(false, Protocol::OpenAi), context()).is_err());
        assert!(ApiBackend::start(config(true, Protocol::Anthropic), context()).is_err());
        assert!(seen.lock().unwrap().is_empty(), "refusal must happen before any HTTP request");
        assert!(test_endpoint(&http, "http://10.0.0.2/v1", Some("k"), "m", true).is_ok());
        assert_eq!(model_list(&http, "http://10.0.0.2/v1", Some("k"), true).unwrap()[0].id, "m");
        let mut backend = ApiBackend::start(config(true, Protocol::OpenAi), context()).unwrap();
        backend.prompt(&[PromptPart::Text("hello".into())]);
        let events = wait_for_turn(&mut backend);
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Done.")), "{events:?}");
        backend.shutdown(true);
        let sent = seen.lock().unwrap();
        assert!(sent.iter().any(|r| r.url == "http://10.0.0.2/v1/chat/completions" && r.method == "POST"));
        assert!(sent.iter().filter(|r| r.url.ends_with("/models")).count() >= 3);
        assert!(sent.iter().all(|r| r.headers.iter().any(|(name, value)| name == "Authorization" && value == "Bearer k")));
    }

    /// A worker with one function tool whose endpoint answers each POST with the next scripted
    /// (status, body); the requests it received are returned too.
    fn scripted_worker(answers: Vec<(u16, Value)>) -> (Worker, Arc<std::sync::Mutex<Vec<Value>>>) {
        scripted_worker_effort(answers, "")
    }

    /// [`scripted_worker`] with the endpoint's reasoning effort set (empty: send nothing).
    fn scripted_worker_effort(answers: Vec<(u16, Value)>, effort: &str) -> (Worker, Arc<std::sync::Mutex<Vec<Value>>>) {
        let answers = std::sync::Mutex::new(answers.into_iter().rev().collect::<Vec<_>>());
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap()).unwrap());
            let (status, v) = answers.lock().unwrap().pop().expect("no request beyond the script");
            Ok((status, v.to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: Some("sk-secret".into()),
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: effort.to_string(),
            openai_responses: false,
        };
        let (events, _rx) = channel();
        let w = Worker {
            cfg,
            mcp: None,
            next: 0,
            tools: vec![json!({"type": "function", "function": {"name": "measure"}})],
            tool_names: vec!["measure".into()],
            history: vec![json!({"role": "user", "content": "hi"})],
            note: super::super::acp::SYSTEM_NOTE.to_string(),
            live_note: Default::default(),
            session_id: "test-session".to_string(),
            gemini_sigs: Default::default(),
            events,
            wake: Arc::new(|| {}),
            cancel: Arc::new(AtomicBool::new(false)),
            calls: Arc::new(AtomicU64::new(0)),
            left_behind: Default::default(),
            no_reasoning: Default::default(),
            no_stream_options: Default::default(),
            no_cache_control: Default::default(),
            service_tier: ServiceTier::Default,
        };
        (w, seen)
    }

    /// A tools server that answers a call only once that call is cancelled, as `run_script` does
    /// with a script that never ends; the first call has the id 1. `silent`: it never answers.
    #[cfg(unix)]
    fn worker_with_an_endless_tool(silent: bool) -> Worker {
        let answer = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"rolled back"}],"isError":true}}"#;
        let answer = if silent { ":".to_string() } else { format!("printf '%s\\n' '{answer}'") };
        let script = format!(
            r#"while read -r line; do case "$line" in *'"requestId":1'[,}}]*) case "$line" in *notifications/cancelled*) {answer};; esac;; esac; done"#
        );
        let argv = ["sh".to_string(), "-c".to_string(), script];
        let (mut worker, _) = scripted_worker(Vec::new());
        worker.mcp = Some(AgentProcess::spawn(&argv, &std::env::temp_dir(), &[], || {}).unwrap());
        worker
    }

    /// #39579: Stop cancels the running call in the tools server, and the call's own answer (its
    /// steps undone) comes back before the message ends. It used to stop waiting and tell nobody.
    #[cfg(unix)]
    #[test]
    fn stop_cancels_the_running_tool_call_and_waits_for_it_to_go_back() {
        let mut worker = worker_with_an_endless_tool(false);
        worker.cancel.store(true, Ordering::Relaxed);
        let answer = worker.mcp_call("tools/call", json!({"name": "run_script", "arguments": {"source": "while (true) {}"}})).unwrap();
        assert_eq!(answer["content"][0]["text"], "rolled back", "{answer}");
        assert_eq!(answer["isError"], true, "{answer}");
        assert!(worker.left_behind.lock().unwrap().is_empty(), "it answered");
    }

    /// #39579: a call whose time is over is cancelled in the server as well.
    #[cfg(unix)]
    #[test]
    fn a_tool_call_past_its_time_is_cancelled_too() {
        let mut worker = worker_with_an_endless_tool(false);
        let answer = worker.mcp_call_within("tools/call", json!({"name": "run_script"}), Duration::from_millis(50), STOP_TIMEOUT).unwrap();
        assert_eq!(answer["content"][0]["text"], "rolled back", "{answer}");
    }

    /// A server that doesn't answer the cancel holds the message up only for the time it is given,
    /// and a request that is not a tool call ends at once.
    #[cfg(unix)]
    #[test]
    fn stop_does_not_wait_for_ever_for_a_silent_server() {
        let mut worker = worker_with_an_endless_tool(true);
        worker.cancel.store(true, Ordering::Relaxed);
        let short = Duration::from_millis(50);
        assert_eq!(worker.mcp_call_within("tools/call", json!({"name": "run_script"}), TOOL_TIMEOUT, short).unwrap_err(), CANCELLED);
        assert!(worker.left_behind.lock().unwrap().contains(&1), "the app hears that the server may still be in it");
        let start = std::time::Instant::now();
        assert_eq!(worker.mcp_call("tools/list", json!({})).unwrap_err(), CANCELLED);
        assert!(start.elapsed() < STOP_TIMEOUT / 2, "listing the tools has nothing to undo");
        worker.cancel.store(false, Ordering::Relaxed);
        let late = worker.mcp_call_within("tools/call", json!({"name": "run_script"}), short, short).unwrap_err();
        assert_eq!(late, "the SolidCraft tools did not answer");
    }

    /// #26214: a model request the operating system has no thread for fails with that reason, plain
    /// and streamed, and reaches no endpoint. Started with `std::thread::spawn`, it ended the app.
    #[test]
    fn a_request_without_a_thread_fails_with_why() {
        let (worker, seen) = scripted_worker(vec![(200, json!({}))]);
        let request = || HttpRequest { method: "POST", url: "http://localhost:1/v1".into(), headers: Vec::new(), body: None, timeout_s: 30 };
        let plain = crate::worker::refused(|| worker.send(request()));
        assert!(plain.is_err_and(|e| e.contains("failed to spawn thread")));
        let stream = super::super::backend::http_stream_fallback(worker.cfg.http.clone());
        let streamed = crate::worker::refused(|| worker.send_stream(&stream, StreamKind::OpenAiChat, request()));
        assert!(streamed.is_err_and(|e| e.contains("failed to spawn thread")));
        assert!(seen.lock().unwrap().is_empty(), "no request was sent");
    }

    /// #26214: an endpoint's conversation runs on a thread of its own. When the operating system
    /// has none, connecting fails with that reason. Started with `std::thread::spawn`, it ended
    /// the app.
    #[test]
    fn a_conversation_without_a_thread_does_not_start_and_says_why() {
        let cfg = scripted_worker(Vec::new()).0.cfg;
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let started = crate::worker::refused(|| ApiBackend::start(cfg, ctx));
        assert!(started.is_err_and(|e| e.contains("failed to spawn thread")));
    }

    #[test]
    fn native_responses_replays_reasoning_and_tool_results_in_order() {
        let reasoning = json!({"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "opaque"});
        let call = json!({"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "measure", "arguments": "{}"});
        let (mut worker, _) = scripted_worker_effort(Vec::new(), "medium");
        let answers = std::sync::Mutex::new(vec![
            json!({"status": "completed", "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Done"}]}]}),
            json!({"status": "completed", "output": [reasoning, call]}),
        ]);
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        worker.cfg.openai_responses = true;
        worker.cfg.base_url = "https://api.openai.com/v1".into();
        worker.service_tier = ServiceTier::Ultrafast;
        worker.cfg.http = Arc::new(move |request| {
            log.lock().unwrap().push(request.clone());
            Ok((200, answers.lock().unwrap().pop().unwrap().to_string().into_bytes()))
        });
        let (events, rx) = channel();
        worker.events = events;
        worker.history.clear();
        worker.turn(vec![PromptPart::Text("Measure it".into()), PromptPart::Image { mime: "image/png".into(), base64: "AA==".into() }]);
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 2);
        let bodies: Vec<Value> = sent.iter().map(|r| serde_json::from_slice(r.body.as_deref().unwrap()).unwrap()).collect();
        for (request, body) in sent.iter().zip(&bodies) {
            assert_eq!(request.url, "https://api.openai.com/v1/responses");
            assert_eq!(request.method, "POST");
            assert!(request.headers.iter().any(|(name, value)| name == "Authorization" && value == "Bearer sk-secret"));
            assert_eq!(body["reasoning"]["effort"], "medium");
            assert_eq!(body["service_tier"], "ultrafast");
            assert_eq!(body["store"], false);
            assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
            assert_eq!(body["tools"][0]["name"], "measure");
            assert_eq!(body["tools"][0]["strict"], false);
            assert!(body.get("messages").is_none() && body.get("reasoning_effort").is_none());
        }
        assert_eq!(bodies[0]["input"][1]["content"][1], json!({"type": "input_image", "image_url": "data:image/png;base64,AA==", "detail": "auto"}));
        assert_eq!(bodies[1]["input"][2], reasoning);
        assert_eq!(bodies[1]["input"][3], call);
        assert_eq!(
            bodies[1]["input"][4],
            json!({"type": "function_call_output", "call_id": "call_1", "output": "no SolidCraft tools in this session"})
        );
        let events: Vec<_> = rx.try_iter().collect();
        assert!(events.iter().any(|event| matches!(event, Event::Text { text, .. } if text == "Done")));
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason.is_empty()));
    }

    #[test]
    fn incomplete_responses_do_not_dispatch_function_calls() {
        let reply = responses_reply(&json!({
            "status": "incomplete",
            "incomplete_details": {"reason": "max_output_tokens"},
            "output": [
                {"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "opaque"},
                {"type": "function_call", "call_id": "call_1", "name": "measure", "arguments": "{"}
            ]
        }));
        let reply = reply.unwrap();
        assert_eq!(reply.stop, "max_tokens");
        assert!(reply.calls.is_empty());
        assert_eq!(reply.assistant["responses_output"], json!([]));
        assert!(responses_reply(&json!({"status": "completed"})).is_err());
    }

    #[test]
    fn incomplete_responses_replay_reasoning_before_retained_messages() {
        let reasoning = |id| json!({"type": "reasoning", "id": id, "summary": [], "encrypted_content": "opaque"});
        let message =
            |status, text| json!({"type": "message", "role": "assistant", "status": status, "content": [{"type": "output_text", "text": text}]});
        let first = message("completed", "Starting the measurement.");
        let partial = message("incomplete", "The volume is");
        let reply = responses_reply(&json!({
            "status": "incomplete",
            "incomplete_details": {"reason": "max_output_tokens"},
            "output": [
                reasoning("rs_1"),
                first,
                reasoning("rs_2"),
                partial,
                reasoning("rs_3"),
                {"type": "function_call", "call_id": "call_1", "name": "measure", "arguments": "{"}
            ]
        }))
        .unwrap();
        assert_eq!(reply.stop, "max_tokens");
        assert!(reply.calls.is_empty());
        assert_eq!(reply.text.last(), Some(&(false, "The volume is".to_string())));
        let next_input = responses_input("system", &[reply.assistant]);
        assert_eq!(next_input[1..], [reasoning("rs_1"), first, reasoning("rs_2"), partial]);
    }

    #[test]
    fn the_responses_connection_test_posts_to_the_selected_protocol() {
        let http: HttpFn = Arc::new(|request| {
            assert_eq!(request.url, "https://api.openai.com/v1/responses");
            assert_eq!(request.method, "POST");
            let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
            assert_eq!(body["model"], "m");
            assert_eq!(body["reasoning"]["effort"], "medium");
            Ok((200, br#"{"status":"completed","output":[]}"#.to_vec()))
        });
        assert!(test_responses_endpoint(&http, "https://api.openai.com/v1/", Some("k"), "m", false, "medium").is_ok());
        assert!(test_responses_endpoint(&http, "http://10.0.0.2/v1", Some("k"), "m", false, "medium").is_err());
    }

    fn refusal() -> (u16, Value) {
        (400, json!({"error": {"message": "Function tools with reasoning_effort are not supported for gpt-6.1-sol in /v1/chat/completions."}}))
    }

    /// Newer OpenAI models answer 400 to function tools without `reasoning_effort: none`: the
    /// request is replayed once with it, and the next ones carry it at once.
    #[test]
    fn a_refusal_of_tools_with_reasoning_effort_is_replayed_once_with_none() {
        let ok = json!({"choices": [{"message": {"role": "assistant", "content": "Done."}}]});
        let (w, seen) = scripted_worker(vec![refusal(), (200, ok.clone()), (200, ok.clone())]);
        assert_eq!(w.request().unwrap().assistant, ok["choices"][0]["message"]);
        assert_eq!(w.request().unwrap().assistant, ok["choices"][0]["message"]);
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 3);
        assert!(sent[0].get("reasoning_effort").is_none());
        assert_eq!(sent[1]["reasoning_effort"], "none");
        assert_eq!(sent[2]["reasoning_effort"], "none");
    }

    /// No loop: a second refusal is the error, after exactly two requests; the message shows the
    /// endpoint's words but never the key; an unrelated 400 is not replayed at all.
    #[test]
    fn the_replay_happens_once_and_only_for_that_refusal() {
        let (w, seen) = scripted_worker(vec![refusal(), refusal()]);
        let e = w.request().unwrap_err();
        assert!(e.starts_with("HTTP 400") && e.contains("reasoning_effort") && !e.contains("sk-secret"), "{e}");
        assert_eq!(seen.lock().unwrap().len(), 2);
        let (w, seen) = scripted_worker(vec![(400, json!({"error": {"message": "context length exceeded"}}))]);
        assert!(w.request().unwrap_err().contains("context length"));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    /// A reasoning effort the user chose goes out as `reasoning_effort` on every request; empty
    /// sends nothing, so existing agents are untouched (#10241).
    #[test]
    fn a_chosen_reasoning_effort_goes_out_on_every_request() {
        let ok = json!({"choices": [{"message": {"role": "assistant", "content": "Done."}}]});
        let (w, seen) = scripted_worker_effort(vec![(200, ok.clone()), (200, ok.clone())], "high");
        assert_eq!(w.request().unwrap().assistant, ok["choices"][0]["message"]);
        assert_eq!(w.request().unwrap().assistant, ok["choices"][0]["message"]);
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0]["reasoning_effort"], "high");
        assert_eq!(sent[1]["reasoning_effort"], "high");
        drop(sent);
        // Empty effort: nothing is sent at all.
        let (w, seen) = scripted_worker(vec![(200, ok)]);
        assert!(w.request().is_ok());
        assert!(seen.lock().unwrap()[0].get("reasoning_effort").is_none());
    }

    /// A chosen effort wins over the #3817 `none` retry: the endpoint's refusal of the effort is
    /// shown to the user after exactly one request, never silently replaced by `none` (#10241).
    #[test]
    fn a_chosen_reasoning_effort_wins_over_the_none_retry() {
        let (w, seen) = scripted_worker_effort(vec![refusal()], "max");
        let e = w.request().unwrap_err();
        assert!(e.starts_with("HTTP 400") && e.contains("reasoning_effort"), "{e}");
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 1, "the refusal is shown, not replayed with none");
        assert_eq!(sent[0]["reasoning_effort"], "max");
    }

    #[test]
    fn plugin_tools_reach_the_model_under_api_names_and_go_back_under_their_own() {
        let list = json!({"tools": [
            {"name": "measure"},
            {"name": "gears.make", "description": "Plugin tool", "inputSchema": {"type": "object"}, "plugin": {"id": "gears"}},
            {"name": "bad name"},
        ]});
        assert_eq!(tool_names(&list), ["measure", "gears__make"]);
        assert_eq!(anthropic_tools(&list)[1]["name"], "gears__make");
        assert_eq!(openai_tools(&list)[1]["function"]["name"], "gears__make");
        assert_eq!(mcp_tool_name("gears__make"), "gears.make");
        assert_eq!(mcp_tool_name("measure"), "measure");
        assert_eq!(mcp_tool_name("skill_reference"), "skill_reference");
        let long = format!("{}.{}", "a".repeat(40), "b".repeat(40));
        assert_eq!(api_tool_name(&long), None, "a name past 64 characters is left out, never sent");
    }

    #[test]
    fn mcp_tools_become_anthropic_tools_without_external_app_tools() {
        let list = json!({"tools": [
            {"name": "batch", "description": "Run commands", "inputSchema": {"type": "object", "properties": {"commands": {"type": "array"}}}},
            {"name": "crash_reports", "description": "x", "inputSchema": {"type": "object"}},
            {"name": "documents", "inputSchema": {"type": "object"}},
            {"name": "quit_app", "inputSchema": {"type": "object"}},
            {"name": "preferences", "inputSchema": {"type": "object"}},
            {"name": "agent_cursor", "inputSchema": {"type": "object"}},
            {"name": "measure"},
        ]});
        let t = anthropic_tools(&list);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0]["name"], "batch");
        assert_eq!(t[0]["input_schema"]["properties"]["commands"]["type"], "array");
        assert_eq!(t[1]["input_schema"]["type"], "object");
        assert_eq!(tool_names(&list), ["batch", "measure"]);
    }

    #[test]
    fn parameterless_object_tool_schemas_always_include_properties_in_all_shapes() {
        let list = json!({"tools": [
            {"name": "gridfinity.info", "description": "Parameterless plugin tool", "inputSchema": {"type": "object"}},
            {"name": "strict.empty", "inputSchema": {"type": "object", "additionalProperties": false}},
            {"name": "null.props", "inputSchema": {"type": "object", "properties": null}},
            {"name": "missing.schema"},
            {"name": "with.props", "inputSchema": {"type": "object", "properties": {"teeth": {"type": "integer"}}}},
        ]});

        let oai = openai_tools(&list);
        assert_eq!(oai.len(), 5);
        assert_eq!(oai[0]["function"]["parameters"], json!({"type": "object", "properties": {}}));
        assert_eq!(oai[1]["function"]["parameters"], json!({"type": "object", "additionalProperties": false, "properties": {}}));
        assert_eq!(oai[2]["function"]["parameters"], json!({"type": "object", "properties": {}}));
        assert_eq!(oai[3]["function"]["parameters"], json!({"type": "object", "properties": {}}));
        assert_eq!(oai[4]["function"]["parameters"]["properties"]["teeth"]["type"], "integer");

        let ant = anthropic_tools(&list);
        assert_eq!(ant.len(), 5);
        assert_eq!(ant[0]["input_schema"], json!({"type": "object", "properties": {}}));
        assert_eq!(ant[1]["input_schema"], json!({"type": "object", "additionalProperties": false, "properties": {}}));
        assert_eq!(ant[2]["input_schema"], json!({"type": "object", "properties": {}}));
        assert_eq!(ant[3]["input_schema"], json!({"type": "object", "properties": {}}));
        assert_eq!(ant[4]["input_schema"]["properties"]["teeth"]["type"], "integer");

        // Go/Responses/Messages/Gemini converters must also fill `"properties": {}` when given
        // OpenAI function tools whose `parameters` is `{"type": "object"}` or omitted.
        let raw_fn_tools = vec![
            json!({"type": "function", "function": {"name": "gridfinity__info", "description": "d", "parameters": {"type": "object"}}}),
            json!({"type": "function", "function": {"name": "no__params"}}),
        ];
        let msg_tools = go_anthropic_tools(&raw_fn_tools);
        assert_eq!(msg_tools.len(), 2);
        assert_eq!(msg_tools[0]["input_schema"], json!({"type": "object", "properties": {}}));
        assert_eq!(msg_tools[1]["input_schema"], json!({"type": "object", "properties": {}}));

        let resp_tools = responses_tools(&raw_fn_tools);
        assert_eq!(resp_tools.len(), 2);
        assert_eq!(resp_tools[0]["parameters"], json!({"type": "object", "properties": {}}));
        assert_eq!(resp_tools[1]["parameters"], json!({"type": "object", "properties": {}}));

        let gem_tools = go_gemini_tools(&raw_fn_tools);
        assert_eq!(gem_tools.len(), 2);
        assert_eq!(gem_tools[0]["parameters"], json!({"type": "object", "properties": {}}));
        assert_eq!(gem_tools[1]["parameters"], json!({"type": "object", "properties": {}}));
    }

    #[test]
    fn anthropic_answers_read_text_thought_and_tool_calls() {
        let r = anthropic_reply(&json!({"content": [
            {"type": "thinking", "thinking": "checking", "signature": "s"},
            {"type": "text", "text": "Measuring."},
            {"type": "tool_use", "id": "t1", "name": "measure", "input": {"body": "b"}},
        ]}));
        assert_eq!(r.text, [(true, "checking".to_string()), (false, "Measuring.".to_string())]);
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.calls[0].id, "t1");
        assert_eq!(r.calls[0].name, "measure");
        assert_eq!(r.calls[0].arguments, Ok(json!({"body": "b"})));
        assert_eq!(r.assistant["role"], "assistant");
        assert_eq!(r.assistant["content"][2]["type"], "tool_use");
        let broken = anthropic_reply(&json!({"content": [{"type": "tool_use", "name": "measure", "input": "no"}]}));
        assert!(broken.calls[0].arguments.is_err());
        // Calls beyond the loop's cap are left out of the answer too: each kept one is answered.
        let many: Vec<Value> = (0..40).map(|i| json!({"type": "tool_use", "id": format!("t{i}"), "name": "measure", "input": {}})).collect();
        let capped = anthropic_reply(&json!({"content": many}));
        assert_eq!(capped.calls.len(), 32);
        assert_eq!(capped.assistant["content"].as_array().unwrap().len(), 32);
    }

    /// Why an answer stopped reaches the turn's end: cut off at the length limit, or declined,
    /// in either protocol (#9495). A call cut off mid-way is neither run nor kept in the history.
    #[test]
    fn answers_say_why_they_stopped() {
        let thinking = json!({"type": "thinking", "thinking": "", "signature": "s"});
        let call = json!({"type": "tool_use", "id": "t1", "name": "measure", "input": {}});
        for (reason, stop) in [("end_turn", ""), ("tool_use", ""), ("max_tokens", "max_tokens"), ("refusal", "refusal"), ("made_up", "")] {
            assert_eq!(anthropic_reply(&json!({"content": [thinking], "stop_reason": reason})).stop, stop, "{reason}");
        }
        assert_eq!(anthropic_reply(&json!({"content": [thinking]})).stop, "");
        let cut = anthropic_reply(&json!({"content": [thinking, call], "stop_reason": "max_tokens"}));
        assert!(cut.calls.is_empty());
        assert_eq!(cut.assistant["content"], json!([thinking]));

        let openai = |finish: &str, message: Value| openai_reply(&json!({"choices": [{"message": message, "finish_reason": finish}]}));
        let calls = json!([{"id": "c1", "type": "function", "function": {"name": "measure", "arguments": "{\"a\""}}]);
        assert_eq!(openai("stop", json!({"content": "Hi"})).stop, "");
        assert_eq!(openai("content_filter", json!({"content": null})).stop, "refusal");
        assert_eq!(openai("stop", json!({"content": null, "refusal": "I can't help with that."})).stop, "refusal");
        let cut = openai("length", json!({"content": null, "tool_calls": calls}));
        assert_eq!(cut.stop, "max_tokens");
        assert!(cut.calls.is_empty());
        assert!(cut.assistant.get("tool_calls").is_none());
    }

    /// The loop ends the turn with the reason: an answer that is only thinking, cut off at the
    /// length limit, ends as `max_tokens`, not as a normal end with nothing said.
    #[test]
    fn a_cut_off_answer_ends_the_turn_as_max_tokens() {
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            let body = json!({"content": [{"type": "thinking", "thinking": "", "signature": "s"}], "stop_reason": "max_tokens"});
            Ok((200, body.to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::Anthropic,
            base_url: "http://localhost:1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: Some("sk-secret".into()),
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        b.prompt(&[PromptPart::Text("look closer".into())]);
        let events = wait_for_turn(&mut b);
        b.shutdown(true);
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason == "max_tokens"), "{events:?}");
    }

    #[test]
    fn anthropic_urls_take_the_base_with_or_without_v1() {
        assert_eq!(endpoint("https://api.anthropic.com", "messages"), "https://api.anthropic.com/v1/messages");
        assert_eq!(endpoint("https://api.anthropic.com/v1", "messages"), "https://api.anthropic.com/v1/messages");
        assert_eq!(endpoint("https://api.anthropic.com/v1/", "messages"), "https://api.anthropic.com/v1/messages");
        assert_eq!(endpoint("https://api.deepseek.com/anthropic/", "models"), "https://api.deepseek.com/anthropic/v1/models");
        assert_eq!(
            endpoint("https://dashscope.aliyuncs.com/apps/anthropic", "messages"),
            "https://dashscope.aliyuncs.com/apps/anthropic/v1/messages"
        );
    }

    /// A scripted Anthropic endpoint: one answer with a tool call, then a plain answer. The loop
    /// runs the tool (here without SolidCraft tools: an unknown tool fails) and reports the end.
    #[test]
    fn the_anthropic_tool_loop_runs_calls_and_ends_the_turn() {
        let answers = std::sync::Mutex::new(vec![
            json!({"content": [{"type": "text", "text": "Done."}]}),
            json!({"content": [
                {"type": "text", "text": "Measuring."},
                {"type": "tool_use", "id": "t1", "name": "measure", "input": {}},
            ]}),
        ]);
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            Ok((200, answers.lock().unwrap().pop().unwrap_or(json!({})).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::Anthropic,
            base_url: "http://localhost:1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: Some("sk-secret".into()),
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        b.prompt(&[PromptPart::Text("measure it".into())]);
        let events = wait_for_turn(&mut b);
        assert_eq!(events.first(), Some(&Event::ToolsAvailable(false)));
        assert!(events.iter().any(|e| matches!(e, Event::Ready { .. })), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, Event::Tool { status: Some(ToolStatus::Failed), .. })), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Done.")), "{events:?}");
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason.is_empty()), "{events:?}");
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0]["system"], super::super::acp::SYSTEM_NOTE);
        assert_eq!(sent[0]["max_tokens"], ANTHROPIC_MAX_TOKENS);
        assert_eq!(sent[1]["messages"].as_array().unwrap().last().unwrap()["content"][0]["type"], "tool_result");
        assert_eq!(sent[1]["messages"].as_array().unwrap().last().unwrap()["content"][0]["tool_use_id"], "t1");
        b.shutdown(true);
    }

    /// Thinking blocks are signed against the conversation before them: once an older view is
    /// dropped, the earlier ones go too, or Claude refuses the request (#9417). Until then, and
    /// for replies after the drop, they are sent back as they came.
    #[test]
    fn a_dropped_view_takes_earlier_thinking_with_it() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            let n = {
                let mut l = log.lock().unwrap();
                l.push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
                l.len()
            };
            let content = if n == 2 {
                json!([{"type": "redacted_thinking", "data": "r2"}])
            } else {
                json!([{"type": "thinking", "thinking": "", "signature": format!("s{n}")}, {"type": "text", "text": format!("Seen {n}.")}])
            };
            Ok((200, json!({"content": content, "stop_reason": "end_turn"}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::Anthropic,
            base_url: "http://localhost:1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: Some("sk-secret".into()),
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        let view = |n: &str| PromptPart::Image { mime: "image/png".into(), base64: format!("V{n}") };
        b.prompt(&[PromptPart::Text("look 1".into()), view("1a"), view("1b")]);
        wait_for_turn(&mut b);
        b.prompt(&[PromptPart::Text("look 2".into()), view("2")]);
        wait_for_turn(&mut b);
        b.prompt(&[PromptPart::Text("look 3".into())]);
        wait_for_turn(&mut b);
        b.prompt(&[PromptPart::Text("and now?".into())]);
        wait_for_turn(&mut b);
        b.shutdown(true);
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 4);
        let replies = |i: usize| -> Vec<Value> {
            sent[i]["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "assistant").map(|m| m["content"].clone()).collect()
        };
        // Two views before the message fit: the reply goes back untouched, signature and all.
        assert_eq!(replies(1)[0][0]["signature"], "s1");
        // A third view before the message drops the oldest: no earlier thinking is left, a
        // thinking-only reply keeps a note, and the words stay.
        let third = replies(2);
        assert_eq!(sent[2]["messages"][0]["content"][1]["text"], DROPPED_VIEW_NOTE);
        assert_eq!(third[0], json!([{"type": "text", "text": "Seen 1."}]));
        assert_eq!(third[1], json!([{"type": "text", "text": DROPPED_THINKING_NOTE}]));
        // Nothing is dropped for the next message, so the reply after the drop keeps its thinking.
        let fourth = replies(3);
        assert_eq!(fourth[..2], third[..]);
        assert_eq!(fourth[2][0]["signature"], "s3");
    }

    /// An Anthropic endpoint whose POSTs answer with the given statuses in turn (then 200), and
    /// the request bodies it was sent.
    fn recording_endpoint(statuses: Vec<u16>) -> (ApiBackend, Arc<std::sync::Mutex<Vec<Value>>>) {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            let n = {
                let mut l = log.lock().unwrap();
                l.push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
                l.len()
            };
            let status = statuses.get(n - 1).copied().unwrap_or(200);
            let body = if status == 200 {
                json!({"content": [{"type": "text", "text": format!("Seen {n}.")}], "stop_reason": "end_turn"})
            } else {
                json!({"error": {"message": "the document could not be read"}})
            };
            Ok((status, body.to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "Test".into(),
            protocol: Protocol::Anthropic,
            base_url: "http://localhost:1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: Some("sk-secret".into()),
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        (ApiBackend::start(cfg, ctx).unwrap(), seen)
    }

    fn pdf_of(name: &str, base64_len: usize) -> PromptPart {
        PromptPart::Document { name: name.into(), uri: String::new(), mime: "application/pdf".into(), base64: "A".repeat(base64_len) }
    }

    /// A message with a PDF the endpoint refuses before any reply is taken back out of the
    /// history, so the next message doesn't send it again (Review: one refused PDF failed every
    /// later message). A refused message with only words stays.
    #[test]
    fn a_refused_pdf_is_not_sent_again() {
        let (mut b, seen) = recording_endpoint(vec![400]);
        b.prompt(&[PromptPart::Text("read this".into()), pdf_of("locked.pdf", 16)]);
        assert!(wait_for_turn(&mut b).iter().any(|e| matches!(e, Event::Error(_))));
        b.prompt(&[PromptPart::Text("and now?".into())]);
        wait_for_turn(&mut b);
        b.shutdown(true);
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(media_bytes(sent[1]["messages"].as_array().unwrap()), 0, "{}", sent[1]["messages"]);
        assert_eq!(sent[1]["messages"].as_array().unwrap().len(), 1, "only the new message");

        let (mut b, seen) = recording_endpoint(vec![503]);
        b.prompt(&[PromptPart::Text("hello".into())]);
        wait_for_turn(&mut b);
        b.prompt(&[PromptPart::Text("again".into())]);
        wait_for_turn(&mut b);
        b.shutdown(true);
        assert_eq!(seen.lock().unwrap()[1]["messages"].as_array().unwrap().len(), 2, "words alone stay");
    }

    /// The pictures and PDFs of one request stay under `MAX_REQUEST_MEDIA`: older ones go first,
    /// and a message whose own are over it is refused before anything is sent (Review: eight
    /// 12 MB PDFs made a 128 MB request).
    #[test]
    fn a_request_keeps_its_pictures_and_pdfs_under_the_limit() {
        let (mut b, seen) = recording_endpoint(Vec::new());
        let big = MAX_REQUEST_MEDIA / 2 + 1;
        b.prompt(&[PromptPart::Text("one".into()), pdf_of("a.pdf", big)]);
        wait_for_turn(&mut b);
        b.prompt(&[PromptPart::Text("two".into()), pdf_of("b.pdf", big)]);
        wait_for_turn(&mut b);
        b.prompt(&[PromptPart::Text("three".into()), pdf_of("c.pdf", big), pdf_of("d.pdf", big)]);
        let events = wait_for_turn(&mut b);
        b.prompt(&[PromptPart::Text("four".into())]);
        wait_for_turn(&mut b);
        b.shutdown(true);
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 3, "the third message is never sent");
        assert!(events.iter().any(|e| matches!(e, Event::Error(_))), "{events:?}");
        let second = sent[1]["messages"].as_array().unwrap();
        assert!(media_bytes(second) <= MAX_REQUEST_MEDIA);
        assert_eq!(second[0]["content"][1]["text"], DROPPED_DOCUMENT_NOTE, "the older PDF went first");
        assert!(media_bytes(&second[2..]) >= big, "the new one went whole");
        let fourth = sent[2]["messages"].as_array().unwrap();
        assert!(!fourth.iter().any(|m| m.to_string().contains("three")), "the refused message is not kept");
    }

    #[test]
    fn the_anthropic_test_sends_one_small_message_and_checks_the_key_rule() {
        crate::i18n::install();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<HttpRequest>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            log.lock().unwrap().push(r.clone());
            Ok((200, json!({"content": [{"type": "text", "text": "Hi"}]}).to_string().into_bytes()))
        });
        let message = test_anthropic_endpoint(&http, "https://api.anthropic.com/v1", Some("sk-k"), "claude-opus-5-5").unwrap();
        assert!(message.contains("claude-opus-5-5"), "{message}");
        let sent = seen.lock().unwrap();
        assert_eq!(sent[0].url, "https://api.anthropic.com/v1/messages");
        assert!(sent[0].headers.iter().any(|(k, v)| k == "anthropic-version" && v == ANTHROPIC_VERSION));
        assert!(sent[0].headers.iter().any(|(k, v)| k == "x-api-key" && v == "sk-k"));
        let body: Value = serde_json::from_slice(sent[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body["max_tokens"], 16);
        assert_eq!(body["messages"][0]["content"], "Hello");
        drop(sent);
        assert!(test_anthropic_endpoint(&http, "http://10.0.0.2/anthropic", Some("k"), "m").is_err());
        assert!(test_anthropic_endpoint(&http, "https://api.anthropic.com", None, "").is_err());
    }

    fn feed_sse(kind: StreamKind, raw: &str) -> (Result<Reply, String>, Vec<(bool, String)>) {
        let mut framer = SseFramer::default();
        let mut parser = SseParser::new(kind);
        let mut emitted = Vec::new();
        let mut emit = |thought: bool, text: &str| emitted.push((thought, text.to_string()));
        for line in raw.lines() {
            if let Some((ev, data)) = framer.push_line(line) {
                parser.on_event(&ev, &data, &mut emit);
            }
        }
        if let Some((ev, data)) = framer.flush() {
            parser.on_event(&ev, &data, &mut emit);
        }
        let reply = parser.into_reply(&mut emit);
        (reply, emitted)
    }

    #[test]
    fn streamed_gemini_tool_signature_reaches_the_next_chat_request() {
        let signed = json!({"id":"c1","type":"function","function":{"name":"inspect_design","arguments":"{}"},
            "extra_content":{"google":{"thought_signature":"test-signature"}}});
        let unsigned = json!({"id":"c2","type":"function","function":{"name":"measure","arguments":"{}"}});
        let mut first = signed.clone();
        first["function"]["arguments"] = json!("{");
        let chunk = |calls: Value| json!({"choices":[{"delta":{"tool_calls":calls}}]});
        let sse = format!("data: {}\n\ndata: {}\n\n", chunk(json!([first, unsigned])), chunk(json!([{"index":0,"function":{"arguments":"}"}}])));
        let reply = feed_sse(StreamKind::OpenAiChat, &sse).0.unwrap();
        assert_eq!(reply.calls.len(), 2);
        let messages = openai_chat_messages(
            "",
            &[
                reply.assistant,
                json!({"role":"tool","tool_call_id":"c1","content":"Untitled"}),
                json!({"role":"tool","tool_call_id":"c2","content":"12 mm"}),
            ],
        );
        let assistant = messages.iter().find(|m| m["role"] == "assistant").unwrap();
        assert_eq!(assistant["tool_calls"], json!([signed, unsigned]));
    }

    #[test]
    fn openai_sse_streams_thinking_text_tool_calls_and_usage() {
        let sse = concat!(
            ": keep-alive\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Plan \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"first.\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"world\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"measure\",\"arguments\":\"{\\\"bo\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"dy\\\":\\\"b1\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1200,\"completion_tokens\":85}}\n\n",
            "data: [DONE]\n\n",
        );
        let (reply, emitted) = feed_sse(StreamKind::OpenAiChat, sse);
        let reply = reply.unwrap();
        assert!(reply.streamed);
        assert_eq!(
            emitted,
            vec![(true, "Plan ".to_string()), (true, "first.".to_string()), (false, "Hello ".to_string()), (false, "world".to_string()),]
        );
        assert_eq!(reply.text, vec![(true, "Plan first.".to_string()), (false, "Hello world".to_string())]);
        assert_eq!(reply.calls.len(), 1);
        assert_eq!(reply.calls[0].id, "call_1");
        assert_eq!(reply.calls[0].name, "measure");
        assert_eq!(reply.calls[0].arguments, Ok(json!({"body": "b1"})));
        assert_eq!(reply.assistant["content"], "Hello world");
        assert_eq!(reply.assistant["reasoning_content"], "Plan first.");
        assert_eq!(reply.assistant["tool_calls"][0]["id"], "call_1");
        assert_eq!(reply.usage, Some(Usage { input_tokens: Some(1200), output_tokens: Some(85), context_window: None, compact_window: None }));
    }

    /// `delta.reasoning_details` split over two chunks comes back as the one entry the
    /// non-streaming reply carries (its text and signature joined, its `index` dropped), so the
    /// next tool request replays it; it shows no thinking text of its own.
    #[test]
    fn openai_sse_joins_reasoning_details_sent_in_two_fragments() {
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_details\":[{\"type\":\"reasoning.text\",\"text\":\"pick \",\"format\":\"anthropic-claude-v1\",\"index\":0}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_details\":[{\"type\":\"reasoning.text\",\"text\":\"the tool\",\"signature\":\"sig-1\",\"index\":0}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"measure\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let (reply, emitted) = feed_sse(StreamKind::OpenAiChat, sse);
        let reply = reply.unwrap();
        assert!(emitted.is_empty(), "{emitted:?}");
        assert_eq!(
            reply.assistant["reasoning_details"],
            json!([{"type": "reasoning.text", "text": "pick the tool", "format": "anthropic-claude-v1", "signature": "sig-1"}])
        );
        assert_eq!(reply.assistant["tool_calls"][0]["id"], "call_1");
        // Exactly what the same reply would carry unstreamed.
        let whole = openai_reply(&json!({"choices": [{"finish_reason": "tool_calls", "message": {
            "role": "assistant", "content": null,
            "reasoning_details": [{"type": "reasoning.text", "text": "pick the tool", "format": "anthropic-claude-v1", "signature": "sig-1", "index": 0}],
            "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "measure", "arguments": "{}"}}]}}]}));
        assert_eq!(reply.assistant["reasoning_details"], whole.assistant["reasoning_details"]);
    }

    #[test]
    fn anthropic_sse_streams_thinking_text_tool_calls_and_usage() {
        let sse = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":500,\"cache_read_input_tokens\":1500,\"output_tokens\":1}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Check size.\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_abc\"}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Meas\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"uring.\"}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"measure\",\"input\":{}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"unit\\\":\\\"mm\\\"}\"}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":64}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n",
        );
        let (reply, emitted) = feed_sse(StreamKind::Anthropic, sse);
        let reply = reply.unwrap();
        assert!(reply.streamed);
        assert_eq!(emitted, vec![(true, "Check size.".to_string()), (false, "Meas".to_string()), (false, "uring.".to_string())]);
        assert_eq!(reply.calls.len(), 1);
        assert_eq!(reply.calls[0].id, "toolu_1");
        assert_eq!(reply.calls[0].name, "measure");
        assert_eq!(reply.calls[0].arguments, Ok(json!({"unit": "mm"})));
        assert_eq!(reply.assistant["content"][0]["signature"], "sig_abc");
        assert_eq!(reply.assistant["content"][1]["text"], "Measuring.");
        assert_eq!(reply.assistant["content"][2]["input"], json!({"unit": "mm"}));
        assert_eq!(reply.usage, Some(Usage { input_tokens: Some(2000), output_tokens: Some(64), context_window: None, compact_window: None }));
    }

    #[test]
    fn responses_sse_streams_reasoning_text_and_completed_usage() {
        let sse = concat!(
            "event: response.reasoning_summary_text.delta\n",
            "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Thinking...\"}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"All \"}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"done.\"}\n\n",
            "event: response.completed\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"All done.\"}]}],\"usage\":{\"input_tokens\":310,\"output_tokens\":42}}}\n\n",
        );
        let (reply, emitted) = feed_sse(StreamKind::Responses, sse);
        let reply = reply.unwrap();
        assert!(reply.streamed);
        assert_eq!(emitted, vec![(true, "Thinking...".to_string()), (false, "All ".to_string()), (false, "done.".to_string())]);
        assert_eq!(reply.usage, Some(Usage { input_tokens: Some(310), output_tokens: Some(42), context_window: None, compact_window: None }));
        assert_eq!(reply.assistant["responses_output"][0]["content"][0]["text"], "All done.");
    }

    #[test]
    fn api_backend_streams_live_chunks_and_falls_back_to_plain_json() {
        use super::super::backend::HttpStreamResponse;
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(|_| Ok((200, b"{\"data\":[]}".to_vec())));
        let turn_num = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = turn_num.clone();
        let http_stream: HttpStreamFn = Arc::new(move |r: &HttpRequest, on_line: &mut dyn FnMut(&str) -> bool| {
            log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
            let n = count.fetch_add(1, Ordering::Relaxed);
            if n == 0 {
                let lines = [
                    r#"data: {"choices":[{"delta":{"reasoning_content":"Think"}}]}"#,
                    "",
                    r#"data: {"choices":[{"delta":{"content":"Hi "}}]}"#,
                    "",
                    r#"data: {"choices":[{"delta":{"content":"there"}}]}"#,
                    "",
                    r#"data: {"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20}}"#,
                    "",
                    "data: [DONE]",
                    "",
                ];
                for line in lines {
                    if !on_line(line) {
                        break;
                    }
                }
                Ok(HttpStreamResponse { status: 200, content_type: "text/event-stream".into(), streamed: true, body: Vec::new() })
            } else {
                // Plain JSON fallback when server replies with application/json.
                let body = json!({
                    "choices": [{"message": {"role": "assistant", "content": "Fallback ok."}}],
                    "usage": {"prompt_tokens": 250, "completion_tokens": 12}
                })
                .to_string()
                .into_bytes();
                Ok(HttpStreamResponse { status: 200, content_type: "application/json".into(), streamed: false, body })
            }
        });
        let cfg = ApiConfig {
            name: "StreamTest".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: Some(http_stream),
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();

        b.prompt(&[PromptPart::Text("first".into())]);
        let events = wait_for_turn(&mut b);
        let texts: Vec<(bool, String)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Text { thought, text } => Some((*thought, text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec![(true, "Think".to_string()), (false, "Hi ".to_string()), (false, "there".to_string())]);
        assert!(
            events.contains(&Event::Usage(Usage { input_tokens: Some(100), output_tokens: Some(20), context_window: None, compact_window: None })),
            "{events:?}"
        );

        b.prompt(&[PromptPart::Text("second".into())]);
        let events = wait_for_turn(&mut b);
        assert!(events.iter().any(|e| matches!(e, Event::Text { thought: false, text } if text == "Fallback ok.")), "{events:?}");
        assert!(
            events.contains(&Event::Usage(Usage { input_tokens: Some(250), output_tokens: Some(12), context_window: None, compact_window: None })),
            "{events:?}"
        );

        let sent = seen.lock().unwrap();
        assert_eq!(sent[0]["stream"], true);
        assert_eq!(sent[0]["stream_options"]["include_usage"], true);
        b.shutdown(true);
    }

    #[test]
    fn api_backend_stream_cancels_between_sse_lines() {
        use super::super::backend::HttpStreamResponse;
        let (first_chunk_tx, first_chunk_rx) = channel::<()>();
        let first_chunk_tx = std::sync::Mutex::new(first_chunk_tx);
        let (resume_tx, resume_rx) = channel::<()>();
        let resume_rx = std::sync::Mutex::new(resume_rx);
        let stopped_early = Arc::new(AtomicBool::new(false));
        let stopped_flag = stopped_early.clone();
        let http: HttpFn = Arc::new(|_| Ok((200, b"{\"data\":[]}".to_vec())));
        let http_stream: HttpStreamFn = Arc::new(move |_r: &HttpRequest, on_line: &mut dyn FnMut(&str) -> bool| {
            let _ = on_line(r#"data: {"choices":[{"delta":{"content":"First"}}]}"#);
            let _ = on_line("");
            let _ = first_chunk_tx.lock().unwrap().send(());
            let _ = resume_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
            if !on_line(r#"data: {"choices":[{"delta":{"content":"Second"}}]}"#) {
                stopped_flag.store(true, Ordering::Relaxed);
            }
            Ok(HttpStreamResponse { status: 200, content_type: "text/event-stream".into(), streamed: true, body: Vec::new() })
        });
        let cfg = ApiConfig {
            name: "CancelStream".into(),
            protocol: Protocol::OpenAi,
            base_url: "http://localhost:1/v1".into(),
            model: "m".into(),
            allow_insecure_http: false,
            key: None,
            http,
            http_stream: Some(http_stream),
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        b.prompt(&[PromptPart::Text("stream it".into())]);
        assert!(first_chunk_rx.recv_timeout(Duration::from_secs(10)).is_ok());
        b.cancel();
        let _ = resume_tx.send(());
        let events = wait_for_turn(&mut b);
        assert!(matches!(events.last(), Some(Event::TurnEnded { reason }) if reason == "cancelled"), "{events:?}");
        assert!(!events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Second")), "{events:?}");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !stopped_early.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(stopped_early.load(Ordering::Relaxed), "on_line must return false after cancel");
        b.shutdown(true);
    }

    fn test_png_base64(tag: u8) -> String {
        let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
        bytes.push(tag);
        super::super::backend::base64(&bytes)
    }

    #[test]
    fn tool_output_extracts_text_and_valid_images_with_guards() {
        let png = test_png_base64(1);
        let jpeg = super::super::backend::base64(&[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10]);
        let gif = super::super::backend::base64(b"GIF89a\x01\x00");
        let webp = super::super::backend::base64(b"RIFF\x12\x00\x00\x00WEBP");

        // Typical MCP `screenshot` / `compare_picture` payload: image + text blocks.
        let r = json!({"content": [
            {"type": "image", "mimeType": "image/png", "data": png},
            {"type": "text", "text": "Front view 800x600"},
        ]});
        let out = extract_tool_output(&r);
        assert!(!out.failed);
        assert_eq!(out.text, "Front view 800x600");
        assert_eq!(out.images, vec![ToolImage { mime_type: "image/png".into(), data_base64: png.clone() }]);
        assert_eq!(out.display_text(), "Front view 800x600");

        // Image-only payload keeps empty text for protocol encoders and fallback text for UI display.
        let image_only = extract_tool_output(&json!({"content": [{"type": "image", "mimeType": "image/png", "data": png}]}));
        assert!(image_only.text.is_empty());
        assert_eq!(image_only.images.len(), 1);
        assert_eq!(image_only.display_text(), TOOL_IMAGE_FALLBACK_TEXT);

        // Plain-text error payload without images.
        let plain_err = extract_tool_output(&json!({"isError": true, "content": [{"type": "text", "text": "no body"}]}));
        assert!(plain_err.failed);
        assert_eq!(plain_err.text, "no body");
        assert!(plain_err.images.is_empty());

        // Supported image formats (including normalized `image/jpg` -> `image/jpeg`).
        let formats = extract_tool_output(&json!({"content": [
            {"type": "image", "mimeType": "IMAGE/JPG", "data": jpeg},
            {"type": "image", "mimeType": "image/gif", "data": gif},
            {"type": "image", "mimeType": "image/webp", "data": webp},
        ]}));
        assert_eq!(formats.images.iter().map(|i| i.mime_type.as_str()).collect::<Vec<_>>(), ["image/jpeg", "image/gif", "image/webp"]);

        // Invalid MIME, malformed or non-canonical base64, wrong magic bytes, and oversized payload fall back cleanly.
        let not_a_png = super::super::backend::base64(b"not actually a png header");
        let huge = format!("{}{}", super::super::backend::base64(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00"), "A".repeat(MAX_TOOL_IMAGE_BASE64));
        let guarded = extract_tool_output(&json!({"content": [
            {"type": "image", "mimeType": "image/svg+xml", "data": png},
            {"type": "image", "mimeType": "image/png", "data": "not-base64!"},
            {"type": "image", "mimeType": "image/png", "data": "AB=="},
            {"type": "image", "mimeType": "image/png", "data": not_a_png},
            {"type": "image", "mimeType": "image/png", "data": huge},
        ]}));
        assert!(guarded.images.is_empty(), "all invalid/oversized images must be rejected");
        assert_eq!(guarded.text.matches(TOOL_IMAGE_FALLBACK_TEXT).count(), 5);

        // Per-result image cap (`MAX_TOOL_IMAGES`) keeps the first four and notes extras.
        let many: Vec<Value> =
            (0..=MAX_TOOL_IMAGES).map(|i| json!({"type": "image", "mimeType": "image/png", "data": test_png_base64(i as u8)})).collect();
        let capped = extract_tool_output(&json!({"content": many}));
        assert_eq!(capped.images.len(), MAX_TOOL_IMAGES);
        assert_eq!(capped.text, TOOL_IMAGE_FALLBACK_TEXT);
    }

    #[test]
    fn tool_result_images_encode_for_all_api_protocols() {
        let png = test_png_base64(7);
        let data_url = format!("data:image/png;base64,{png}");
        let screenshot_out = extract_tool_output(&json!({"content": [
            {"type": "image", "mimeType": "image/png", "data": png},
            {"type": "text", "text": "Front view saved"},
        ]}));
        let image_only_out = extract_tool_output(&json!({"content": [
            {"type": "image", "mimeType": "image/png", "data": png},
        ]}));
        let measure_out = ToolOutput::plain("volume: 1000 mm^3".into(), false);

        // 1. Direct Anthropic Messages: native `tool_result.content` array with `text` + `image`.
        let direct_anthropic = anthropic_tool_result("tu_1", &screenshot_out);
        assert_eq!(direct_anthropic["type"], "tool_result");
        assert_eq!(direct_anthropic["tool_use_id"], "tu_1");
        assert_eq!(direct_anthropic["is_error"], false);
        assert_eq!(
            direct_anthropic["content"],
            json!([
                {"type": "text", "text": "Front view saved"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": png}},
            ])
        );
        assert_eq!(anthropic_tool_result("tu_2", &measure_out)["content"], "volume: 1000 mm^3");

        // Shared OpenAI-shaped history with a multi-tool round (screenshot with image + plain measure).
        let history = vec![
            json!({"role": "user", "content": "check the part"}),
            json!({"role": "assistant", "content": null, "tool_calls": [
                {"id": "c1", "type": "function", "function": {"name": "screenshot", "arguments": "{\"view\":\"front\"}"}},
                {"id": "c2", "type": "function", "function": {"name": "measure", "arguments": "{}"}},
            ]}),
            openai_tool_message("c1", &screenshot_out),
            openai_tool_message("c2", &measure_out),
        ];

        // 2. OpenAI Chat Completions: plain string `role: "tool"` messages (no `tool_images` key),
        // followed immediately by one `role: "user"` message carrying the `image_url` data URI.
        let chat = openai_chat_messages("sys", &history);
        assert_eq!(chat.len(), 6, "{chat:?}");
        assert_eq!(chat[3]["role"], "tool");
        assert_eq!(chat[3]["tool_call_id"], "c1");
        assert_eq!(chat[3]["content"], "Front view saved");
        assert!(chat[3].get("tool_images").is_none(), "internal field must never go on the wire");
        assert_eq!(chat[4]["role"], "tool");
        assert_eq!(chat[4]["tool_call_id"], "c2");
        assert_eq!(chat[4]["content"], "volume: 1000 mm^3");
        assert_eq!(chat[5]["role"], "user");
        assert_eq!(chat[5]["content"][0], json!({"type": "text", "text": TOOL_IMAGES_NOTE}));
        assert_eq!(chat[5]["content"][1], json!({"type": "image_url", "image_url": {"url": data_url}}));

        // Image-only tool result gets fallback string in Chat Completions `role: "tool"`.
        let img_only_chat = openai_chat_messages("sys", &[openai_tool_message("c9", &image_only_out)]);
        assert_eq!(img_only_chat[1]["content"], TOOL_IMAGE_FALLBACK_TEXT);
        assert_eq!(img_only_chat[2]["content"][1]["image_url"]["url"], data_url);

        // 3. OpenCode Go Anthropic Messages: native `image` base64 block inside `tool_result.content`.
        let go_anthropic = go_anthropic_messages(&history);
        assert_eq!(go_anthropic.len(), 3);
        assert_eq!(go_anthropic[2]["role"], "user");
        assert_eq!(
            go_anthropic[2]["content"][0],
            json!({
                "type": "tool_result",
                "tool_use_id": "c1",
                "content": [
                    {"type": "text", "text": "Front view saved"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": png}},
                ],
            })
        );
        assert_eq!(go_anthropic[2]["content"][1]["content"], "volume: 1000 mm^3");

        // 4. OpenAI Responses API: `function_call_output.output` carries `input_text` + `input_image`,
        // and `Worker::responses_body` adds `"detail": "auto"` to tool `input_image` parts too.
        let responses = responses_input("sys", &history);
        let fc_out = responses.iter().find(|i| i["type"] == "function_call_output" && i["call_id"] == "c1").unwrap();
        assert_eq!(
            fc_out["output"],
            json!([
                {"type": "input_text", "text": "Front view saved"},
                {"type": "input_image", "image_url": data_url},
            ])
        );
        let measure_fc = responses.iter().find(|i| i["type"] == "function_call_output" && i["call_id"] == "c2").unwrap();
        assert_eq!(measure_fc["output"], "volume: 1000 mm^3");

        let (mut worker, _) = scripted_worker(Vec::new());
        worker.cfg.openai_responses = true;
        worker.history = history.clone();
        let body = worker.responses_body();
        let body_fc = body["input"].as_array().unwrap().iter().find(|i| i["type"] == "function_call_output" && i["call_id"] == "c1").unwrap();
        assert_eq!(body_fc["output"][1], json!({"type": "input_image", "image_url": data_url, "detail": "auto"}));

        // 5. Gemini: `functionResponse` parts followed by `inlineData` in the same `user` turn.
        let gemini = go_gemini_contents(&history, &std::collections::HashMap::new());
        assert_eq!(gemini.len(), 3);
        assert_eq!(gemini[2]["role"], "user");
        assert_eq!(
            gemini[2]["parts"],
            json!([
                {"functionResponse": {"name": "screenshot", "response": {"output": "Front view saved"}}},
                {"functionResponse": {"name": "measure", "response": {"output": "volume: 1000 mm^3"}}},
                {"inlineData": {"mimeType": "image/png", "data": png}},
            ])
        );
    }

    #[test]
    fn drop_old_views_prunes_tool_result_images_for_openai_and_anthropic() {
        let make_out = |n: u8| {
            extract_tool_output(&json!({"content": [
                {"type": "image", "mimeType": "image/png", "data": test_png_base64(n)},
                {"type": "text", "text": format!("view {n}")},
            ]}))
        };

        // OpenAI-shaped history with 4 tool-result screenshots (> MAX_HISTORY_IMAGES == 2).
        let mut openai_history = vec![json!({"role": "user", "content": "inspect all sides"})];
        for n in 1..=4 {
            openai_history.push(json!({"role": "assistant", "content": null, "tool_calls": [
                {"id": format!("c{n}"), "type": "function", "function": {"name": "compare_picture", "arguments": "{}"}},
            ]}));
            openai_history.push(openai_tool_message(&format!("c{n}"), &make_out(n)));
        }
        assert!(drop_old_views(&mut openai_history, MAX_HISTORY_IMAGES));

        // Verify all 4 OpenAI-history wire formats carry only the 2 newest images and keep notes for dropped ones.
        let p3 = test_png_base64(3);
        let p4 = test_png_base64(4);
        let u3 = format!("data:image/png;base64,{p3}");
        let u4 = format!("data:image/png;base64,{p4}");
        let chat = openai_chat_messages("sys", &openai_history);
        let chat_urls: Vec<&str> = chat.iter().filter_map(|m| m["content"].as_array()).flatten().filter_map(openai_part_image_url).collect();
        assert_eq!(chat_urls, vec![u3.as_str(), u4.as_str()]);
        // Pruned tool rounds emit no extra `user` message and carry `DROPPED_VIEW_NOTE` in their `tool` content.
        assert_eq!(chat.iter().filter(|m| m["role"] == "user").count(), 3, "initial user + 2 active image rounds");
        let pruned_tool = chat.iter().find(|m| m["role"] == "tool" && m["tool_call_id"] == "c1").unwrap();
        assert_eq!(pruned_tool["content"], format!("view 1\n{DROPPED_VIEW_NOTE}"));

        let responses = responses_input("sys", &openai_history);
        let resp_c1 = responses.iter().find(|i| i["type"] == "function_call_output" && i["call_id"] == "c1").unwrap();
        assert_eq!(resp_c1["output"], format!("view 1\n{DROPPED_VIEW_NOTE}"));
        let resp_c4 = responses.iter().find(|i| i["type"] == "function_call_output" && i["call_id"] == "c4").unwrap();
        assert_eq!(resp_c4["output"][1]["image_url"], format!("data:image/png;base64,{p4}"));

        let go_anth = go_anthropic_messages(&openai_history);
        let anth_data: Vec<&str> = go_anth
            .iter()
            .filter_map(|m| m["content"].as_array())
            .flatten()
            .filter(|b| b["type"] == "tool_result")
            .filter_map(|b| b["content"].as_array())
            .flatten()
            .filter_map(|b| b.pointer("/source/data").and_then(Value::as_str))
            .collect();
        assert_eq!(anth_data, vec![p3.as_str(), p4.as_str()]);

        let gemini = go_gemini_contents(&openai_history, &std::collections::HashMap::new());
        let gem_data: Vec<&str> = gemini
            .iter()
            .filter_map(|m| m["parts"].as_array())
            .flatten()
            .filter_map(|p| p.pointer("/inlineData/data").and_then(Value::as_str))
            .collect();
        assert_eq!(gem_data, vec![p3.as_str(), p4.as_str()]);

        // Anthropic-shaped history mixing a user-attached image with tool_result screenshots.
        let mut anth_history = vec![
            user_message(Protocol::Anthropic, &[PromptPart::Text("ref".into()), PromptPart::Image { mime: "image/png".into(), base64: "U0".into() }]),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "screenshot", "input": {}}]}),
            json!({"role": "user", "content": [anthropic_tool_result("t1", &make_out(1))]}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t2", "name": "screenshot", "input": {}}]}),
            json!({"role": "user", "content": [anthropic_tool_result("t2", &make_out(2))]}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t3", "name": "compare_picture", "input": {}}]}),
            json!({"role": "user", "content": [anthropic_tool_result("t3", &make_out(3))]}),
        ];
        assert!(drop_old_views(&mut anth_history, MAX_HISTORY_IMAGES));
        // The message being sent keeps every picture of its own (#16458): the reference the user
        // attached stays, and the tool screenshots after it keep their newest two.
        assert_eq!(anth_history[0]["content"][1]["source"]["data"], "U0");
        assert_eq!(
            anth_history[2]["content"][0]["content"],
            json!([{"type": "text", "text": "view 1"}, {"type": "text", "text": DROPPED_VIEW_NOTE}])
        );
        assert_eq!(anth_history[4]["content"][0]["content"][1]["source"]["data"], test_png_base64(2));
        assert_eq!(anth_history[6]["content"][0]["content"][1]["source"]["data"], test_png_base64(3));
    }

    #[test]
    fn openrouter_and_anthropic_model_detection_matches_only_expected_targets() {
        assert!(is_openrouter("https://openrouter.ai/api/v1"));
        assert!(is_openrouter("https://OPENROUTER.AI/api/v1/"));
        assert!(is_openrouter("https://api.openrouter.ai/v1"));
        assert!(!is_openrouter("https://api.openai.com/v1"));
        assert!(!is_openrouter("http://localhost:11434/v1"));
        assert!(!is_openrouter("https://notopenrouter.ai/v1"));
        assert!(!is_openrouter("https://example.com/openrouter.ai/v1"));

        assert!(is_anthropic_model("anthropic/claude-haiku-5.5"));
        assert!(is_anthropic_model("anthropic/claude-sonnet-4.5:thinking"));
        assert!(is_anthropic_model("claude-opus-4-6"));
        assert!(is_anthropic_model("provider/claude-3.5-sonnet"));
        assert!(!is_anthropic_model("openai/gpt-4o"));
        assert!(!is_anthropic_model("google/gemini-2.5-pro"));
        assert!(!is_anthropic_model("deepseek/deepseek-chat"));
        assert!(!is_anthropic_model(""));
    }

    #[test]
    fn prompt_cache_control_sent_only_for_anthropic_and_openrouter_claude() {
        let run_turn = |protocol: Protocol, base_url: &str, model: &str| -> Value {
            let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
            let log = seen.clone();
            let http: HttpFn = Arc::new(move |r: &HttpRequest| {
                if r.method == "GET" {
                    return Ok((200, b"{\"data\":[]}".to_vec()));
                }
                log.lock().unwrap().push(serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap());
                let resp = match protocol {
                    Protocol::OpenAi => json!({"choices": [{"message": {"role": "assistant", "content": "Ok."}}]}),
                    Protocol::Anthropic => json!({"content": [{"type": "text", "text": "Ok."}]}),
                };
                Ok((200, resp.to_string().into_bytes()))
            });
            let cfg = ApiConfig {
                name: "CacheTest".into(),
                protocol,
                base_url: base_url.into(),
                model: model.into(),
                allow_insecure_http: false,
                key: Some("sk-k".into()),
                http,
                http_stream: None,
                request_timeout_s: 300,
                reasoning_effort: String::new(),
                openai_responses: false,
            };
            let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
            let mut b = ApiBackend::start(cfg, ctx).unwrap();
            b.prompt(&[PromptPart::Text("hi".into())]);
            wait_for_turn(&mut b);
            b.shutdown(true);
            seen.lock().unwrap().remove(0)
        };

        let expected = json!({"type": "ephemeral"});
        let anth = run_turn(Protocol::Anthropic, "https://api.anthropic.com/v1", "claude-sonnet-4-6");
        assert_eq!(anth["cache_control"], expected);

        let or_claude = run_turn(Protocol::OpenAi, "https://openrouter.ai/api/v1", "anthropic/claude-haiku-5.5");
        assert_eq!(or_claude["cache_control"], expected);

        let or_openai = run_turn(Protocol::OpenAi, "https://openrouter.ai/api/v1", "openai/gpt-4o");
        assert!(or_openai.get("cache_control").is_none(), "{or_openai}");

        let ollama = run_turn(Protocol::OpenAi, "http://localhost:11434/v1", "claude-local");
        assert!(ollama.get("cache_control").is_none(), "{ollama}");

        let direct_openai = run_turn(Protocol::OpenAi, "https://api.openai.com/v1", "gpt-4o");
        assert!(direct_openai.get("cache_control").is_none(), "{direct_openai}");
    }

    #[test]
    fn prompt_cache_control_falls_back_when_endpoint_rejects_field() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(move |r: &HttpRequest| {
            if r.method == "GET" {
                return Ok((200, b"{\"data\":[]}".to_vec()));
            }
            let body: Value = serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap();
            let has_cc = body.get("cache_control").is_some();
            log.lock().unwrap().push(body);
            if has_cc {
                return Ok((400, json!({"error": {"message": "Unknown field: cache_control"}}).to_string().into_bytes()));
            }
            Ok((200, json!({"choices": [{"message": {"role": "assistant", "content": "Ok."}}]}).to_string().into_bytes()))
        });
        let cfg = ApiConfig {
            name: "FallbackTest".into(),
            protocol: Protocol::OpenAi,
            base_url: "https://openrouter.ai/api/v1".into(),
            model: "anthropic/claude-haiku-5.5".into(),
            allow_insecure_http: false,
            key: Some("sk-k".into()),
            http,
            http_stream: None,
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        b.prompt(&[PromptPart::Text("first".into())]);
        let events = wait_for_turn(&mut b);
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Ok.")), "{events:?}");
        b.prompt(&[PromptPart::Text("second".into())]);
        wait_for_turn(&mut b);
        // Switching models re-enables cache_control probing for the newly chosen model.
        b.set_model("anthropic/claude-sonnet-4-6");
        b.prompt(&[PromptPart::Text("third".into())]);
        wait_for_turn(&mut b);
        b.shutdown(true);

        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 5);
        assert!(sent[0].get("cache_control").is_some(), "initial attempt includes cache_control");
        assert!(sent[1].get("cache_control").is_none(), "retry strips cache_control");
        assert!(sent[2].get("cache_control").is_none(), "subsequent turn remembers refusal");
        assert!(sent[3].get("cache_control").is_some(), "model switch retries cache_control");
        assert!(sent[4].get("cache_control").is_none(), "second refusal strips again");
    }

    #[test]
    fn prompt_cache_control_sent_and_falls_back_when_streaming() {
        use super::super::backend::HttpStreamResponse;
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let log = seen.clone();
        let http: HttpFn = Arc::new(|_| Ok((200, b"{\"data\":[]}".to_vec())));
        let http_stream: HttpStreamFn = Arc::new(move |r: &HttpRequest, on_line: &mut dyn FnMut(&str) -> bool| {
            let body: Value = serde_json::from_slice(r.body.as_deref().unwrap_or(b"null")).unwrap();
            let has_cc = body.get("cache_control").is_some();
            log.lock().unwrap().push(body);
            if has_cc {
                let err = json!({"error": {"message": "Extra inputs are not permitted: cache_control"}}).to_string().into_bytes();
                return Ok(HttpStreamResponse { status: 400, content_type: "application/json".into(), streamed: false, body: err });
            }
            for line in [
                r#"data: {"type":"message_start","message":{"usage":{"input_tokens":10,"output_tokens":1}}}"#,
                "",
                r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
                "",
                r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Stream ok"}}"#,
                "",
                r#"data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}"#,
                "",
            ] {
                if !on_line(line) {
                    break;
                }
            }
            Ok(HttpStreamResponse { status: 200, content_type: "text/event-stream".into(), streamed: true, body: Vec::new() })
        });
        let cfg = ApiConfig {
            name: "StreamCacheTest".into(),
            protocol: Protocol::Anthropic,
            base_url: "https://api.anthropic.com/v1".into(),
            model: "claude-sonnet-4-6".into(),
            allow_insecure_http: false,
            key: Some("sk-k".into()),
            http,
            http_stream: Some(http_stream),
            request_timeout_s: 300,
            reasoning_effort: String::new(),
            openai_responses: false,
        };
        let ctx = StartContext { cwd: std::env::temp_dir(), bridge: None, tools: None, wake: Box::new(|| {}) };
        let mut b = ApiBackend::start(cfg, ctx).unwrap();
        b.prompt(&[PromptPart::Text("hi".into())]);
        let events = wait_for_turn(&mut b);
        assert!(events.iter().any(|e| matches!(e, Event::Text { text, .. } if text == "Stream ok")), "{events:?}");
        b.prompt(&[PromptPart::Text("again".into())]);
        wait_for_turn(&mut b);
        b.shutdown(true);

        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0]["cache_control"], json!({"type": "ephemeral"}));
        assert!(sent[1].get("cache_control").is_none());
        assert!(sent[2].get("cache_control").is_none());
    }
}
