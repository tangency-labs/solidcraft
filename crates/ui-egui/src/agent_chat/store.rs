//! Persistent per-design Assistant conversations in SolidCraft's app data folder (#1539, #12471).
//!
//! Layout under `<data_dir>/agent-chat/`:
//! - `designs/<path-hash>/`: conversations for saved designs (keyed by normalized full path).
//! - `unsaved/<recovery-id>/`: conversations for unsaved designs tied to their recovery entry.
//! - `shared/`: dedicated conversation store when "Keep one chat across design tabs" is enabled.
//!
//! Inside each key folder:
//! - `context.json`: metadata recording the key kind, original design path, active id, timestamp.
//! - `active/`: current conversation (`meta.json`, `transcript.jsonl`, `plan.json`, `draft.json`, `assets/`).
//! - `archive/<conv-id>/`: past conversations archived when starting a New chat.
//!
//! Nothing is written beside the design file or inside `.sc`, and restored chats never restore
//! file-read permissions (`by_path` stays empty, #16458).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
#[cfg(not(unix))]
use solidcraft_engine::io::safe_write::write_atomic;

use super::acp::{PermissionOption, ToolStatus};
use super::context::{Context, Entry as ContextEntry, Kind as ContextKind};
use super::times::Stamp;
use super::{Item, MAX_ITEMS, MAX_PICTURE_BYTES, Picture, QuotePill, Revision};

const STORE_VERSION: u32 = 1;
const MAX_TRANSCRIPT_BYTES: u64 = 32 << 20;
const MAX_META_BYTES: u64 = 2 << 20;
// Sized to hold the full composer limit plus up to MAX_PENDING (20) max-length UTF-8 queued
// messages, context chips, and quote pills without dropping queued work.
const MAX_DRAFT_BYTES: u64 = 16 << 20;
const MAX_TITLE_CHARS: usize = 84;
const MAX_SAFE_ID_LEN: usize = 128;

static NEXT_CONV_SEQ: AtomicU64 = AtomicU64::new(1);

/// Default per-user storage root (`<data_dir>/agent-chat`).
///
/// In unit/integration tests this returns `None` so unrelated UI tests never touch the user's
/// real app data folder; persistence tests pass an explicit temporary root.
pub(crate) fn default_root() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    solidcraft_engine::recovery::data_dir().map(|dir| dir.join("agent-chat"))
}

/// Generate a fresh, filesystem-safe conversation id.
pub(crate) fn new_conversation_id() -> String {
    let now_ms = unix_ms_now();
    let seq = NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("conv-{now_ms}-{seq}")
}

fn new_write_tag() -> String {
    let now_ms = unix_ms_now();
    let pid = std::process::id();
    let seq = NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("w-{now_ms}-{pid}-{seq}")
}

/// Ownership token of the `active/` folder a conversation last loaded from or wrote to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveStamp {
    pub id: String,
    pub updated_at: u64,
    pub write_tag: Option<String>,
}

pub(crate) fn unix_ms_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)).unwrap_or(0)
}

/// Identifies which storage bucket a conversation belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StoreKey {
    Design { path: String, key: String },
    Unsaved { id: String },
    Shared,
}

impl StoreKey {
    pub(crate) fn design(path: &str) -> Option<Self> {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return None;
        }
        let key = design_path_key(trimmed);
        Some(Self::Design { path: trimmed.to_string(), key })
    }

    pub(crate) fn unsaved(id: &str) -> Option<Self> {
        if !is_safe_segment(id) {
            return None;
        }
        Some(Self::Unsaved { id: id.to_string() })
    }

    pub(crate) fn dir(&self, root: &Path) -> PathBuf {
        match self {
            Self::Design { key, .. } => root.join("designs").join(key),
            Self::Unsaved { id } => root.join("unsaved").join(id),
            Self::Shared => root.join("shared"),
        }
    }

    fn kind_label(&self) -> &'static str {
        match self {
            Self::Design { .. } => "design",
            Self::Unsaved { .. } => "unsaved",
            Self::Shared => "shared",
        }
    }

    fn design_path(&self) -> Option<&str> {
        match self {
            Self::Design { path, .. } => Some(path.as_str()),
            Self::Unsaved { .. } | Self::Shared => None,
        }
    }
}

/// Normalize a design path and hash it into a 32-hex-char (128-bit) directory key.
pub(crate) fn design_path_key(path: &str) -> String {
    let normalized = normalize_path_for_key(path);
    let digest = Sha256::digest(normalized.as_bytes());
    let mut out = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn normalize_path_for_key(raw: &str) -> String {
    let p = Path::new(raw);
    let resolved = resolve_path_for_key(p);
    let mut s = resolved.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
            s = format!(r"\\{stripped}");
        } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
            s = stripped.to_string();
        }
        s = s.replace('\\', "/").to_lowercase();
    }
    while s.len() > 1 && s.ends_with('/') && !(cfg!(windows) && s.len() == 3 && s.as_bytes().get(1) == Some(&b':')) {
        s.pop();
    }
    s
}

/// Resolve symlinks/mapped prefixes even when the leaf file no longer exists (for example,
/// right after a rename in a folder reached through a symlink) by canonicalizing the deepest
/// existing ancestor and re-appending the remaining path segments.
fn resolve_path_for_key(p: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(p) {
        return canon;
    }
    let normalized = lexical_normalize(p);
    let mut tail = Vec::new();
    let mut cur = normalized.as_path();
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        let probe = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
        if let Ok(mut canon_parent) = fs::canonicalize(probe) {
            for seg in tail.into_iter().rev() {
                canon_parent.push(seg);
            }
            return canon_parent;
        }
        if parent.as_os_str().is_empty() {
            break;
        }
        cur = parent;
    }
    normalized
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_safe_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_SAFE_ID_LEN
        && !s.starts_with('.')
        && !s.contains("..")
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Summary of an archived conversation for the chat history switcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArchiveSummary {
    pub id: String,
    pub title: String,
    pub updated_at: u64,
    pub message_count: usize,
    pub agent_id: Option<String>,
    pub model: String,
}

/// Queued follow-up message persisted in `draft.json` (carries its non-sensitive `Context` and
/// `QuotePill` markers, excluding live selection handles and file-read grants).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredPending {
    pub text: String,
    #[serde(default)]
    pub image: bool,
    #[serde(default)]
    pub context: StoredContext,
    #[serde(default)]
    pub quotes: Vec<StoredQuotePill>,
}

/// Draft and queued composer state persisted alongside the transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredDraft {
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub attach_view: bool,
    #[serde(default = "default_true")]
    pub attach_selection: bool,
    #[serde(default)]
    pub quotes: Vec<StoredQuotePill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_texts: Vec<String>,
    #[serde(default)]
    pub pending_messages: Vec<StoredPending>,
}

impl Default for StoredDraft {
    fn default() -> Self {
        Self {
            input: String::new(),
            attach_view: false,
            attach_selection: true,
            quotes: Vec::new(),
            pending_texts: Vec::new(),
            pending_messages: Vec::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

impl StoredDraft {
    pub(crate) fn is_empty(&self) -> bool {
        self.input.trim().is_empty()
            && self.pending_texts.is_empty()
            && self.pending_messages.is_empty()
            && self.quotes.is_empty()
            && !self.attach_view
            && self.attach_selection
    }
}

/// Everything captured from an `AgentChat` to persist to disk.
#[derive(Clone)]
pub(crate) struct ConversationSnapshot {
    pub id: String,
    pub expected_active: Option<ActiveStamp>,
    pub created_at: u64,
    pub updated_at: u64,
    pub agent_id: Option<String>,
    pub model: String,
    pub mode: String,
    pub config_choices: BTreeMap<String, String>,
    pub session_id: Option<String>,
    pub session_cwd: Option<String>,
    pub session_agent_id: Option<String>,
    pub agent_base_url: Option<String>,
    pub design_fingerprint: Option<String>,
    pub items: Vec<Item>,
    pub times: Vec<Stamp>,
    pub draft: StoredDraft,
}

impl ConversationSnapshot {
    pub(crate) fn has_transcript(&self) -> bool {
        !self.items.is_empty()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty() && self.draft.is_empty()
    }

    fn title(&self) -> String {
        for item in &self.items {
            if let Item::User { text, .. } = item {
                let compact = compact_whitespace(text);
                if !compact.is_empty() {
                    return truncate_chars(&compact, MAX_TITLE_CHARS);
                }
            }
        }
        String::new()
    }

    fn message_count(&self) -> usize {
        self.items.iter().filter(|item| matches!(item, Item::User { .. })).count()
    }

    fn latest_plan(&self) -> Option<&[(String, String)]> {
        self.items.iter().rev().find_map(|item| match item {
            Item::Plan(entries) => Some(entries.as_slice()),
            _ => None,
        })
    }
}

/// Everything loaded back from disk to hydrate an `AgentChat`.
pub(crate) struct LoadedConversation {
    pub id: String,
    pub disk_stamp: ActiveStamp,
    pub created_at: u64,
    pub agent_id: Option<String>,
    pub model: String,
    pub mode: String,
    pub config_choices: BTreeMap<String, String>,
    pub session_id: Option<String>,
    pub session_cwd: Option<String>,
    pub session_agent_id: Option<String>,
    pub agent_base_url: Option<String>,
    pub design_fingerprint: Option<String>,
    pub items: Vec<Item>,
    pub times: Vec<Stamp>,
    pub draft: StoredDraft,
}

#[derive(Serialize, Deserialize)]
struct ContextFile {
    version: u32,
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    design_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_id: Option<String>,
    updated_at: u64,
}

#[derive(Serialize, Deserialize)]
struct MetaFile {
    version: u32,
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    created_at: u64,
    #[serde(default)]
    updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    write_tag: Option<String>,
    #[serde(default)]
    message_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_id: Option<String>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    mode: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    config_choices: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    design_fingerprint: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PlanFile {
    version: u32,
    entries: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize)]
struct TranscriptLine {
    item: StoredItem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stamp: Option<StoredStamp>,
}

#[derive(Serialize, Deserialize)]
struct StoredStamp {
    at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    took: Option<(f64, bool)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredQuotePill {
    pub id: u32,
    pub label: String,
    pub full_text: String,
}

impl From<&QuotePill> for StoredQuotePill {
    fn from(q: &QuotePill) -> Self {
        Self { id: q.id, label: q.label.clone(), full_text: q.full_text.clone() }
    }
}

impl From<StoredQuotePill> for QuotePill {
    fn from(q: StoredQuotePill) -> Self {
        Self { id: q.id, label: q.label, full_text: q.full_text }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredPicture {
    asset: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    view: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StoredContextKind {
    Element,
    Feature,
    Body,
    Other,
}

impl From<ContextKind> for StoredContextKind {
    fn from(kind: ContextKind) -> Self {
        match kind {
            ContextKind::Element => Self::Element,
            ContextKind::Feature => Self::Feature,
            ContextKind::Body => Self::Body,
            ContextKind::Other => Self::Other,
        }
    }
}

impl From<StoredContextKind> for ContextKind {
    fn from(kind: StoredContextKind) -> Self {
        match kind {
            StoredContextKind::Element => Self::Element,
            StoredContextKind::Feature => Self::Feature,
            StoredContextKind::Body => Self::Body,
            StoredContextKind::Other => Self::Other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredContextEntry {
    pub kind: StoredContextKind,
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub group: u32,
    #[serde(default)]
    pub attached: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredContext {
    #[serde(default)]
    pub items: Vec<StoredContextEntry>,
    #[serde(default)]
    pub omitted: usize,
    #[serde(default)]
    pub groups: Vec<(u32, String)>,
}

impl StoredContext {
    pub(crate) fn from_context(ctx: &Context) -> Self {
        Self {
            items: ctx
                .items
                .iter()
                .map(|e| StoredContextEntry {
                    kind: e.kind.into(),
                    label: e.label.clone(),
                    detail: e.detail.clone(),
                    names: e.names.clone(),
                    group: e.group,
                    attached: e.attached,
                })
                .collect(),
            omitted: ctx.omitted,
            groups: ctx.groups.clone(),
        }
    }

    pub(crate) fn into_context(self) -> Context {
        Context {
            items: self
                .items
                .into_iter()
                .map(|e| ContextEntry {
                    kind: e.kind.into(),
                    label: e.label,
                    detail: e.detail,
                    sels: Vec::new(),
                    names: e.names,
                    vertex_document: None,
                    group: e.group,
                    cut: None,
                    attached: e.attached,
                })
                .collect(),
            omitted: self.omitted,
            groups: self.groups,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredToolStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl From<ToolStatus> for StoredToolStatus {
    fn from(s: ToolStatus) -> Self {
        match s {
            ToolStatus::Pending => Self::Pending,
            ToolStatus::InProgress => Self::InProgress,
            ToolStatus::Completed => Self::Completed,
            ToolStatus::Failed => Self::Failed,
        }
    }
}

impl From<StoredToolStatus> for ToolStatus {
    fn from(s: StoredToolStatus) -> Self {
        match s {
            StoredToolStatus::Pending => Self::Pending,
            StoredToolStatus::InProgress => Self::InProgress,
            StoredToolStatus::Completed => Self::Completed,
            StoredToolStatus::Failed => Self::Failed,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredPermissionOption {
    id: String,
    name: String,
    kind: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredItem {
    User {
        text: String,
        #[serde(default)]
        image: bool,
        #[serde(default)]
        pictures: Vec<StoredPicture>,
        #[serde(default)]
        context: StoredContext,
        #[serde(default)]
        files: Vec<String>,
        #[serde(default)]
        quotes: Vec<StoredQuotePill>,
    },
    Agent {
        #[serde(default)]
        thought: bool,
        text: String,
    },
    Tool {
        id: String,
        title: String,
        kind: String,
        #[serde(default)]
        status: Option<StoredToolStatus>,
        #[serde(default)]
        input: Option<Value>,
        #[serde(default)]
        output: Option<String>,
    },
    Plan {
        entries: Vec<(String, String)>,
    },
    Permission {
        key: u64,
        title: String,
        #[serde(default)]
        options: Vec<StoredPermissionOption>,
        #[serde(default)]
        answer: Option<String>,
        #[serde(default)]
        plan: Option<String>,
    },
    Approval {
        id: u64,
        title: String,
        tool: String,
        #[serde(default)]
        answer: Option<bool>,
    },
    Changes {
        steps: usize,
        #[serde(default)]
        summary: Vec<String>,
        #[serde(default)]
        features: Vec<u64>,
        #[serde(default)]
        undone: bool,
    },
    Notice {
        text: String,
        #[serde(default)]
        error: bool,
    },
}

/// Persistent conversation store rooted at `<data_dir>/agent-chat`.
#[derive(Clone, Debug)]
pub(crate) struct Store {
    root: PathBuf,
}

impl Store {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub(crate) fn from_override(override_root: Option<&Path>) -> Option<Self> {
        override_root.map(Path::to_path_buf).or_else(default_root).map(Self::new)
    }

    /// Persist the active conversation for `key`. An empty snapshot is a no-op so an unhydrated or
    /// blank tab can never overwrite a previously saved conversation on disk; clearing `active/`
    /// happens only via explicit [`Self::archive_active`] (New chat) or [`Self::clear_active_draft`].
    ///
    /// Ownership rule: `save_active` only replaces an existing `active/` folder whose `meta.json`
    /// matches `snapshot.expected_active` (same id, `updated_at`, and `write_tag`). Any other
    /// existing `active/` folder (from another design/instance, written by another program after
    /// load, or with a missing/unreadable `meta.json`) is moved to `archive/` first so no
    /// conversation is ever lost. If the preserved folder had the same id as `snapshot.id`, the
    /// saved conversation is forked to a fresh id so each id has a single writer.
    pub(crate) fn save_active(&self, key: &StoreKey, snapshot: &ConversationSnapshot) -> Result<Option<ActiveStamp>, String> {
        if snapshot.is_empty() {
            return Ok(None);
        }
        let key_dir = key.dir(&self.root);
        create_private_dir_all(&key_dir).map_err(|e| format!("could not create chat folder: {e}"))?;
        let preserved_id = preserve_existing_active_to_archive(&key_dir, snapshot.expected_active.as_ref())?;
        let taken = preserved_id.as_deref() == Some(snapshot.id.as_str())
            || archived_by_another(&key_dir.join("archive"), &snapshot.id, snapshot.expected_active.as_ref());
        let effective_id = if taken { new_conversation_id() } else { snapshot.id.clone() };
        let active_dir = key_dir.join("active");
        let staged_dir = key_dir.join(format!(".active-save-tmp-{}-{}", std::process::id(), NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed)));
        if staged_dir.exists() {
            let _ = fs::remove_dir_all(&staged_dir);
        }
        let same_owner = active_dir.is_dir() && active_owned_by(&active_dir, snapshot.expected_active.as_ref());
        let existing_assets = active_dir.join("assets");
        let existing_assets = (same_owner && existing_assets.is_dir()).then_some(existing_assets.as_path());
        let write_tag = Some(new_write_tag());
        let mut to_write = snapshot.clone();
        to_write.id = effective_id.clone();
        if let Err(e) = write_conversation_dir(&staged_dir, &to_write, true, existing_assets, write_tag.as_deref()) {
            let _ = fs::remove_dir_all(&staged_dir);
            return Err(e);
        }
        replace_dir_staged(&staged_dir, &active_dir)?;
        self.write_context(&key_dir, key, Some(&effective_id), snapshot.updated_at)?;
        // Once `effective_id` is live in `active/`, drop any stale earlier archived snapshot of
        // that same id (each id has one writer, so alternating writers keep only the other
        // writer's latest version in `archive/`).
        if is_safe_segment(&effective_id) && preserved_id.as_deref() != Some(effective_id.as_str()) {
            let stale_archive = key_dir.join("archive").join(&effective_id);
            if stale_archive.is_dir() {
                let _ = fs::remove_dir_all(&stale_archive);
            }
        }
        Ok(Some(ActiveStamp { id: effective_id, updated_at: snapshot.updated_at, write_tag }))
    }

    /// Update only `active/draft.json` in place when `active/` already exists on disk and still
    /// matches `expected`, avoiding re-encoding `transcript.jsonl` and rewriting image assets
    /// while the user types or while a turn is streaming.
    ///
    /// Returns `Ok(true)` when `active/draft.json` was updated (or removed) in place, or
    /// `Ok(false)` when `active/` does not yet exist on disk, was written by another instance,
    /// belongs to another conversation, or has an unreadable `meta.json`, so the caller falls
    /// back to [`Self::save_active`] (which preserves any foreign/unreadable `active/` to
    /// `archive/` first).
    pub(crate) fn save_active_draft_only(&self, key: &StoreKey, expected: Option<&ActiveStamp>, draft: &StoredDraft) -> Result<bool, String> {
        let key_dir = key.dir(&self.root);
        recover_pending_prev(&key_dir);
        let active_dir = key_dir.join("active");
        if !active_dir.is_dir() || !active_owned_by(&active_dir, expected) {
            return Ok(false);
        }
        let draft_path = active_dir.join("draft.json");
        if draft.is_empty() {
            if draft_path.is_file() {
                fs::remove_file(&draft_path).map_err(|e| format!("could not remove draft.json: {e}"))?;
            }
            let transcript_empty = fs::metadata(active_dir.join("transcript.jsonl")).map(|m| m.len() == 0).unwrap_or(true);
            if transcript_empty {
                fs::remove_dir_all(&active_dir).map_err(|e| format!("could not remove active conversation folder: {e}"))?;
                self.write_context(&key_dir, key, None, unix_ms_now())?;
            }
        } else {
            let bytes = encode_bounded_draft(draft, usize::try_from(MAX_DRAFT_BYTES).unwrap_or(usize::MAX))?;
            write_private_atomic(&draft_path, &bytes).map_err(|e| format!("write draft.json: {e}"))?;
        }
        Ok(true)
    }

    /// Remove a previously persisted draft-only `active/` snapshot when the user explicitly clears
    /// the draft before sending any message. Leaves disk untouched unless `active/` still matches
    /// `expected`.
    pub(crate) fn clear_active_draft(&self, key: &StoreKey, expected: Option<&ActiveStamp>) -> Result<(), String> {
        let key_dir = key.dir(&self.root);
        recover_pending_prev(&key_dir);
        let active_dir = key_dir.join("active");
        if !active_dir.is_dir() || !active_owned_by(&active_dir, expected) {
            return Ok(());
        }
        let draft_path = active_dir.join("draft.json");
        if draft_path.is_file() {
            fs::remove_file(&draft_path).map_err(|e| format!("could not remove draft.json: {e}"))?;
        }
        let transcript_empty = fs::metadata(active_dir.join("transcript.jsonl")).map(|m| m.len() == 0).unwrap_or(true);
        if transcript_empty {
            fs::remove_dir_all(&active_dir).map_err(|e| format!("could not remove active conversation folder: {e}"))?;
            self.write_context(&key_dir, key, None, unix_ms_now())?;
        }
        Ok(())
    }

    /// Load the active conversation for `key`, if one exists on disk.
    pub(crate) fn load_active(&self, key: &StoreKey) -> Result<Option<LoadedConversation>, String> {
        let key_dir = key.dir(&self.root);
        recover_pending_prev(&key_dir);
        let active_dir = key_dir.join("active");
        if !active_dir.is_dir() {
            return Ok(None);
        }
        read_conversation_dir(&active_dir, true).map(Some)
    }

    /// Archive a non-empty conversation under `archive/<conv-id>/` and clear `active/`.
    ///
    /// Ownership rule: any existing `active/` folder that does not match `snapshot.expected_active`
    /// (including another program's newer write with the same id or an unreadable/corrupt
    /// `meta.json` folder with an intact transcript) is moved to `archive/` first before `active/`
    /// is removed.
    pub(crate) fn archive_active(&self, key: &StoreKey, snapshot: &ConversationSnapshot) -> Result<Option<ArchiveSummary>, String> {
        let key_dir = key.dir(&self.root);
        let preserved_id = preserve_existing_active_to_archive(&key_dir, snapshot.expected_active.as_ref())?;
        let active_dir = key_dir.join("active");
        if !snapshot.has_transcript() {
            if active_dir.exists() {
                fs::remove_dir_all(&active_dir).map_err(|e| format!("could not clear active conversation folder: {e}"))?;
            }
            self.write_context(&key_dir, key, None, snapshot.updated_at)?;
            return Ok(None);
        }
        let archive_root = key_dir.join("archive");
        create_private_dir_all(&archive_root).map_err(|e| format!("create archive folder: {e}"))?;
        let conflicted_same_id = preserved_id.as_deref() == Some(snapshot.id.as_str())
            || archived_by_another(&archive_root, &snapshot.id, snapshot.expected_active.as_ref());
        let (archive_dir, final_id, replace_existing) = if conflicted_same_id {
            let fresh = new_conversation_id();
            let dir = unique_archive_dir(&archive_root, &fresh);
            let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or(&fresh).to_string();
            (dir, name, false)
        } else {
            let id = if is_safe_segment(&snapshot.id) { snapshot.id.clone() } else { new_conversation_id() };
            (archive_root.join(&id), id, true)
        };
        let mut archived = snapshot.clone();
        archived.id = final_id.clone();
        let staged = archive_root.join(format!(".archive-tmp-{}-{}", std::process::id(), NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed)));
        if staged.exists() {
            let _ = fs::remove_dir_all(&staged);
        }
        let same_owner = active_dir.is_dir() && active_owned_by(&active_dir, snapshot.expected_active.as_ref());
        let existing_assets = active_dir.join("assets");
        let existing_assets = (same_owner && existing_assets.is_dir()).then_some(existing_assets.as_path());
        let write_tag = Some(new_write_tag());
        if let Err(e) = write_conversation_dir(&staged, &archived, true, existing_assets, write_tag.as_deref()) {
            let _ = fs::remove_dir_all(&staged);
            return Err(e);
        }
        if replace_existing {
            replace_dir_staged(&staged, &archive_dir)?;
        } else if let Err(e) = fs::rename(&staged, &archive_dir) {
            let _ = fs::remove_dir_all(&staged);
            return Err(format!("could not commit archive folder: {e}"));
        } else {
            sync_dir(&archive_root);
        }
        if active_dir.exists() {
            fs::remove_dir_all(&active_dir).map_err(|e| format!("could not clear active conversation folder: {e}"))?;
        }
        self.write_context(&key_dir, key, None, snapshot.updated_at)?;
        Ok(Some(ArchiveSummary {
            id: final_id,
            title: archived.title(),
            updated_at: archived.updated_at,
            message_count: archived.message_count(),
            agent_id: archived.agent_id,
            model: archived.model,
        }))
    }

    /// List archived conversations for `key`, sorted newest-first.
    pub(crate) fn list_archives(&self, key: &StoreKey) -> Vec<ArchiveSummary> {
        let archive_root = key.dir(&self.root).join("archive");
        let Ok(entries) = fs::read_dir(&archive_root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_safe_segment(dir_name) {
                continue;
            }
            let meta_path = path.join("meta.json");
            let Ok(bytes) = read_bounded(&meta_path, MAX_META_BYTES) else {
                continue;
            };
            let Ok(meta) = serde_json::from_slice::<MetaFile>(&bytes) else {
                continue;
            };
            out.push(ArchiveSummary {
                id: dir_name.to_string(),
                title: meta.title,
                updated_at: meta.updated_at,
                message_count: meta.message_count,
                agent_id: meta.agent_id,
                model: meta.model,
            });
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| b.id.cmp(&a.id)));
        out
    }

    /// Restore an archived conversation into `active/`, archiving `current` first if non-empty.
    pub(crate) fn restore_archive(
        &self,
        key: &StoreKey,
        archive_id: &str,
        current: Option<&ConversationSnapshot>,
    ) -> Result<Option<LoadedConversation>, String> {
        if !is_safe_segment(archive_id) {
            return Err("invalid archive id".into());
        }
        let key_dir = key.dir(&self.root);
        let src_dir = key_dir.join("archive").join(archive_id);
        if !src_dir.is_dir() {
            return Ok(None);
        }
        let loaded = read_conversation_dir(&src_dir, true)?;
        if let Some(cur) = current
            && cur.has_transcript()
        {
            let _ = self.archive_active(key, cur)?;
        } else {
            let _ = preserve_existing_active_to_archive(&key_dir, current.and_then(|c| c.expected_active.as_ref()))?;
        }
        let active_dir = key_dir.join("active");
        let staged_dir = key_dir.join(".active-restore-tmp");
        if staged_dir.exists() {
            let _ = fs::remove_dir_all(&staged_dir);
        }
        copy_dir_recursive(&src_dir, &staged_dir)?;
        replace_dir_staged(&staged_dir, &active_dir)?;
        // Commit context.json BEFORE removing the source archive so a write failure never loses
        // the selected archive from both active storage and history.
        self.write_context(&key_dir, key, Some(&loaded.id), unix_ms_now())?;
        let _ = fs::remove_dir_all(&src_dir);
        Ok(Some(loaded))
    }

    /// Permanently remove one archived conversation.
    pub(crate) fn delete_archive(&self, key: &StoreKey, archive_id: &str) -> Result<(), String> {
        if !is_safe_segment(archive_id) {
            return Err("invalid archive id".into());
        }
        let target = key.dir(&self.root).join("archive").join(archive_id);
        if target.is_dir() {
            fs::remove_dir_all(&target).map_err(|e| format!("could not delete archive: {e}"))?;
        }
        Ok(())
    }

    /// Save As (`v1.sc` -> `v2.sc`): copy only the active conversation to `to`, keeping `from`'s
    /// active conversation and archived past chats intact. If `to` already had a saved active
    /// conversation, archive it under `to/archive/` before replacing it so prior history is never lost.
    #[cfg(test)]
    pub(crate) fn copy_active_to(&self, from: &StoreKey, to: &StoreKey) -> Result<(), String> {
        self.copy_active_inner(from, None, to, false).map(|_| ())
    }

    /// Whether `key/active/` is safe for this window to flush/detach during Save As: true when
    /// `key/active/` does not yet exist on disk, or when its `meta.json` matches `expected`.
    pub(crate) fn owns_or_absent_active(&self, key: &StoreKey, expected: Option<&ActiveStamp>) -> bool {
        let key_dir = key.dir(&self.root);
        recover_pending_prev(&key_dir);
        let active_dir = key_dir.join("active");
        !active_dir.is_dir() || active_owned_by(&active_dir, expected)
    }

    /// Read the current ownership stamp of `key/active/`, if present and readable.
    pub(crate) fn active_stamp(&self, key: &StoreKey) -> Option<ActiveStamp> {
        let key_dir = key.dir(&self.root);
        recover_pending_prev(&key_dir);
        let active_dir = key_dir.join("active");
        active_dir.is_dir().then(|| read_meta_stamp(&active_dir)).flatten()
    }

    /// Save As (`v1.sc` -> `v2.sc`) for live ACP sessions: stage the copy (including the live
    /// `session_id`) for `to`, detach `from`'s `session_id` BEFORE publishing `to/active/`, and
    /// then commit `to/active/` so an interrupted Save As can never leave both designs pointing at
    /// the same live ACP session on disk.
    ///
    /// Ownership rule: returns `Ok(false)` without touching `from` or `to` when `from/active/`
    /// does not match `expected_from` (for example, when another SolidCraft window took over
    /// `from/active/` with its own conversation or live session).
    pub(crate) fn copy_active_detaching_source_session(
        &self,
        from: &StoreKey,
        expected_from: Option<&ActiveStamp>,
        to: &StoreKey,
    ) -> Result<bool, String> {
        self.copy_active_inner(from, expected_from, to, true)
    }

    fn copy_active_inner(
        &self,
        from: &StoreKey,
        expected_from: Option<&ActiveStamp>,
        to: &StoreKey,
        detach_source_session: bool,
    ) -> Result<bool, String> {
        if from == to {
            return Ok(true);
        }
        let from_dir = from.dir(&self.root);
        recover_pending_prev(&from_dir);
        let src_active = from_dir.join("active");
        if !src_active.is_dir() {
            return Ok(false);
        }
        if detach_source_session && !active_owned_by(&src_active, expected_from) {
            return Ok(false);
        }
        let dst_dir = to.dir(&self.root);
        let dst_active = dst_dir.join("active");
        let staged = dst_dir.join(format!(".active-copy-tmp-{}-{}", std::process::id(), NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed)));
        if staged.exists() {
            let _ = fs::remove_dir_all(&staged);
        }
        copy_dir_recursive(&src_active, &staged)?;
        if detach_source_session {
            match self.clear_session_id(from, expected_from) {
                Ok(true) => {}
                Ok(false) => {
                    let _ = fs::remove_dir_all(&staged);
                    return Ok(false);
                }
                Err(e) => {
                    let _ = fs::remove_dir_all(&staged);
                    return Err(e);
                }
            }
        }
        preserve_existing_active_to_archive(&dst_dir, None)?;
        replace_dir_staged(&staged, &dst_active)?;
        let active_id = read_meta_id(&dst_active);
        self.write_context(&dst_dir, to, active_id.as_deref(), unix_ms_now())?;
        Ok(true)
    }

    /// Clear persisted ACP session identity from `key`'s active `meta.json` while keeping its
    /// transcript, plan, draft, and archives intact. Called on the source design after Save As so
    /// the original file cannot later resume the live ACP session that continued on the new file.
    ///
    /// Ownership rule: leaves `key/active/` untouched and returns `Ok(false)` when `active/` does
    /// not match `expected`.
    pub(crate) fn clear_session_id(&self, key: &StoreKey, expected: Option<&ActiveStamp>) -> Result<bool, String> {
        let key_dir = key.dir(&self.root);
        recover_pending_prev(&key_dir);
        let active_dir = key_dir.join("active");
        if !active_dir.is_dir() || !active_owned_by(&active_dir, expected) {
            return Ok(false);
        }
        let meta_path = active_dir.join("meta.json");
        let bytes = read_bounded(&meta_path, MAX_META_BYTES)?;
        let mut meta: MetaFile = serde_json::from_slice(&bytes).map_err(|e| format!("parse meta.json: {e}"))?;
        if meta.session_id.is_none() && meta.session_cwd.is_none() {
            return Ok(true);
        }
        meta.session_id = None;
        meta.session_cwd = None;
        meta.session_agent_id = None;
        meta.write_tag = Some(new_write_tag());
        let out = serde_json::to_vec_pretty(&meta).map_err(|e| format!("encode meta.json: {e}"))?;
        write_private_atomic(&meta_path, &out).map_err(|e| format!("write meta.json: {e}"))?;
        Ok(true)
    }

    /// First save of an unsaved design: move `unsaved/<id>/` (active + archives) to `designs/<key>/`.
    pub(crate) fn promote_unsaved(&self, unsaved_id: &str, design_path: &str) -> Result<(), String> {
        let Some(from) = StoreKey::unsaved(unsaved_id) else {
            return Ok(());
        };
        let Some(to) = StoreKey::design(design_path) else {
            return Ok(());
        };
        let src_dir = from.dir(&self.root);
        if !src_dir.is_dir() {
            return Ok(());
        }
        let dst_dir = to.dir(&self.root);
        merge_key_dir_move(&src_dir, &dst_dir)?;
        let active_id = read_meta_id(&dst_dir.join("active"));
        self.write_context(&dst_dir, &to, active_id.as_deref(), unix_ms_now())?;
        Ok(())
    }

    /// Recovery handoff: move `unsaved/<old_id>/` to `unsaved/<new_id>/`.
    pub(crate) fn move_unsaved(&self, old_id: &str, new_id: &str) -> Result<(), String> {
        if old_id == new_id {
            return Ok(());
        }
        let (Some(from), Some(to)) = (StoreKey::unsaved(old_id), StoreKey::unsaved(new_id)) else {
            return Ok(());
        };
        let src_dir = from.dir(&self.root);
        if !src_dir.is_dir() {
            return Ok(());
        }
        let dst_dir = to.dir(&self.root);
        merge_key_dir_move(&src_dir, &dst_dir)?;
        let active_id = read_meta_id(&dst_dir.join("active"));
        self.write_context(&dst_dir, &to, active_id.as_deref(), unix_ms_now())?;
        Ok(())
    }

    /// Host file rename: move `designs/<old_key>/` to `designs/<new_key>/`.
    pub(crate) fn move_design(&self, old_path: &str, new_path: &str) -> Result<(), String> {
        let (Some(from), Some(to)) = (StoreKey::design(old_path), StoreKey::design(new_path)) else {
            return Ok(());
        };
        if from == to {
            return Ok(());
        }
        let src_dir = from.dir(&self.root);
        if !src_dir.is_dir() {
            return Ok(());
        }
        let dst_dir = to.dir(&self.root);
        merge_key_dir_move(&src_dir, &dst_dir)?;
        let active_id = read_meta_id(&dst_dir.join("active"));
        self.write_context(&dst_dir, &to, active_id.as_deref(), unix_ms_now())?;
        Ok(())
    }

    /// Cleanly discard an unsaved tab's storage folder when the user closes it without saving.
    pub(crate) fn remove_unsaved(&self, unsaved_id: &str) {
        let Some(key) = StoreKey::unsaved(unsaved_id) else {
            return;
        };
        let dir = key.dir(&self.root);
        if dir.is_dir() {
            let _ = fs::remove_dir_all(&dir);
        }
    }

    fn write_context(&self, key_dir: &Path, key: &StoreKey, active_id: Option<&str>, updated_at: u64) -> Result<(), String> {
        create_private_dir_all(key_dir).map_err(|e| format!("could not create chat folder: {e}"))?;
        let context = ContextFile {
            version: STORE_VERSION,
            kind: key.kind_label().to_string(),
            design_path: key.design_path().map(str::to_string),
            active_id: active_id.map(str::to_string),
            updated_at,
        };
        let bytes = serde_json::to_vec_pretty(&context).map_err(|e| format!("encode context.json: {e}"))?;
        write_private_atomic(&key_dir.join("context.json"), &bytes).map_err(|e| format!("write context.json: {e}"))
    }
}

fn create_private_dir_all(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Write a file directly into a private staging directory (not yet visible at its live target
/// path) without per-file directory fsyncs; the caller syncs the directory once before commit.
fn write_private_staged(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        create_private_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true).mode(0o600);
        let mut file = opts.open(path)?;
        file.write_all(bytes)?;
        file.sync_data()?;
        drop(file);
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        write_atomic(path, bytes, false)
    }
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        create_private_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let pid = std::process::id();
        let seq = NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{name}.{pid}.{seq}.tmp"));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true).mode(0o600);
        let mut file = opts.open(&tmp)?;
        if let Err(e) = file.write_all(bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = file.sync_all() {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        drop(file);
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        sync_dir(parent);
        Ok(())
    }
    #[cfg(not(unix))]
    {
        write_atomic(path, bytes, false)
    }
}

/// Swap a fully-written staged conversation directory into `target` so an interrupted save never
/// mixes files from two different save generations.
fn replace_dir_staged(staged: &Path, target: &Path) -> Result<(), String> {
    replace_dir_staged_inner(staged, target, true)
}

/// Like [`replace_dir_staged`], but keeps `staged` intact when a rename fails so a caller moving
/// the only copy of an existing conversation can restore it instead of losing data.
fn replace_dir_staged_preserving_source(staged: &Path, target: &Path) -> Result<(), String> {
    replace_dir_staged_inner(staged, target, false)
}

fn replace_dir_staged_inner(staged: &Path, target: &Path, remove_staged_on_err: bool) -> Result<(), String> {
    let Some(parent) = target.parent() else {
        return Err("invalid conversation target path".into());
    };
    let backup = if target.file_name().and_then(|n| n.to_str()) == Some("active") {
        parent.join(".active-prev")
    } else {
        parent.join(format!(".replace-prev-{}-{}", std::process::id(), NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed)))
    };
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    let had_target = target.exists();
    if had_target && let Err(e) = fs::rename(target, &backup) {
        if remove_staged_on_err {
            let _ = fs::remove_dir_all(staged);
        }
        return Err(format!("could not rotate previous conversation folder: {e}"));
    }
    if let Err(e) = fs::rename(staged, target) {
        if had_target && backup.exists() {
            let _ = fs::rename(&backup, target);
        }
        if remove_staged_on_err {
            let _ = fs::remove_dir_all(staged);
        }
        return Err(format!("could not commit conversation folder: {e}"));
    }
    sync_dir(parent);
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

fn write_conversation_dir(
    dir: &Path,
    snapshot: &ConversationSnapshot,
    include_draft: bool,
    existing_assets_dir: Option<&Path>,
    write_tag: Option<&str>,
) -> Result<(), String> {
    create_private_dir_all(dir).map_err(|e| format!("create conversation folder: {e}"))?;
    let assets_dir = dir.join("assets");
    let mut encoded_lines: Vec<Vec<u8>> = Vec::with_capacity(snapshot.items.len());
    for (idx, item) in snapshot.items.iter().enumerate() {
        let stored_item = item_to_stored(item, &assets_dir, existing_assets_dir)?;
        let stamp = snapshot.times.get(idx).filter(|s| s.known()).map(|s| StoredStamp { at: s.at, took: s.took });
        let line = TranscriptLine { item: stored_item, stamp };
        let mut encoded = serde_json::to_vec(&line).map_err(|e| format!("encode transcript line: {e}"))?;
        encoded.push(b'\n');
        encoded_lines.push(encoded);
    }
    // Enforce the reader's `MAX_TRANSCRIPT_BYTES` cap by keeping the newest suffix that fits so a
    // saved snapshot is always readable on reopen.
    let limit = usize::try_from(MAX_TRANSCRIPT_BYTES).unwrap_or(usize::MAX);
    let lines = bound_encoded_lines(&encoded_lines, limit);
    write_private_staged(&dir.join("transcript.jsonl"), &lines).map_err(|e| format!("write transcript.jsonl: {e}"))?;

    if let Some(entries) = snapshot.latest_plan() {
        let plan = PlanFile { version: STORE_VERSION, entries: entries.to_vec() };
        let bytes = serde_json::to_vec_pretty(&plan).map_err(|e| format!("encode plan.json: {e}"))?;
        write_private_staged(&dir.join("plan.json"), &bytes).map_err(|e| format!("write plan.json: {e}"))?;
    } else {
        let plan_path = dir.join("plan.json");
        if plan_path.exists() {
            let _ = fs::remove_file(&plan_path);
        }
    }

    let draft_path = dir.join("draft.json");
    if include_draft && !snapshot.draft.is_empty() {
        let bytes = encode_bounded_draft(&snapshot.draft, usize::try_from(MAX_DRAFT_BYTES).unwrap_or(usize::MAX))?;
        write_private_staged(&draft_path, &bytes).map_err(|e| format!("write draft.json: {e}"))?;
    } else if draft_path.exists() {
        fs::remove_file(&draft_path).map_err(|e| format!("remove draft.json: {e}"))?;
    }

    let meta = MetaFile {
        version: STORE_VERSION,
        id: snapshot.id.clone(),
        title: snapshot.title(),
        created_at: snapshot.created_at,
        updated_at: snapshot.updated_at,
        write_tag: write_tag.map(str::to_string),
        message_count: snapshot.message_count(),
        agent_id: snapshot.agent_id.clone(),
        model: snapshot.model.clone(),
        mode: snapshot.mode.clone(),
        config_choices: snapshot.config_choices.clone(),
        session_id: snapshot.session_id.clone(),
        session_cwd: snapshot.session_cwd.clone(),
        session_agent_id: snapshot.session_agent_id.clone(),
        agent_base_url: snapshot.agent_base_url.clone(),
        design_fingerprint: snapshot.design_fingerprint.clone(),
    };
    let meta_bytes = serde_json::to_vec_pretty(&meta).map_err(|e| format!("encode meta.json: {e}"))?;
    write_private_staged(&dir.join("meta.json"), &meta_bytes).map_err(|e| format!("write meta.json: {e}"))?;
    if assets_dir.is_dir() {
        sync_dir(&assets_dir);
    }
    sync_dir(dir);
    Ok(())
}

fn bound_encoded_lines(encoded_lines: &[Vec<u8>], limit: usize) -> Vec<u8> {
    let mut kept_bytes = 0usize;
    let mut start_idx = encoded_lines.len();
    for (idx, line) in encoded_lines.iter().enumerate().rev() {
        if kept_bytes.saturating_add(line.len()) > limit {
            break;
        }
        kept_bytes += line.len();
        start_idx = idx;
    }
    let mut lines = Vec::with_capacity(kept_bytes);
    for line in encoded_lines.get(start_idx..).unwrap_or_default() {
        lines.extend_from_slice(line);
    }
    lines
}

fn encode_bounded_draft(draft: &StoredDraft, limit: usize) -> Result<Vec<u8>, String> {
    let mut normalized = draft.clone();
    // Never duplicate pending text into both `pending_texts` and `pending_messages`.
    if !normalized.pending_messages.is_empty() {
        normalized.pending_texts.clear();
    }
    let bytes = serde_json::to_vec(&normalized).map_err(|e| format!("encode draft.json: {e}"))?;
    if bytes.len() > limit {
        return Err(format!("draft.json exceeds size limit ({} > {limit})", bytes.len()));
    }
    Ok(bytes)
}

fn read_conversation_dir(dir: &Path, include_draft: bool) -> Result<LoadedConversation, String> {
    let meta_path = dir.join("meta.json");
    let meta = match read_bounded(&meta_path, MAX_META_BYTES) {
        Ok(bytes) => serde_json::from_slice::<MetaFile>(&bytes).map_err(|e| format!("parse meta.json: {e}"))?,
        Err(e) => return Err(format!("read meta.json: {e}")),
    };

    let assets_dir = dir.join("assets");
    let mut items = Vec::new();
    let mut times = Vec::new();
    let transcript_path = dir.join("transcript.jsonl");
    if transcript_path.is_file() {
        let raw = read_bounded(&transcript_path, MAX_TRANSCRIPT_BYTES)?;
        let text = String::from_utf8_lossy(&raw);
        for (line_no, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<TranscriptLine>(trimmed) {
                Ok(parsed) => {
                    if let Some(item) = stored_to_item(parsed.item, &assets_dir) {
                        items.push(item);
                        let stamp = parsed.stamp.map_or(Stamp::default(), |s| Stamp { at: s.at, took: s.took });
                        times.push(stamp);
                        if items.len() >= MAX_ITEMS {
                            break;
                        }
                    }
                }
                Err(e) => {
                    log::warn!("agent_chat store: skipping corrupt transcript line {} in {}: {e}", line_no + 1, transcript_path.display());
                }
            }
        }
    }

    // If byte-cap retention evicted the last `Item::Plan` from `transcript.jsonl`, restore the
    // separately persisted `plan.json` so the UI and fallback seeding still see the saved plan.
    if !items.iter().any(|item| matches!(item, Item::Plan(entries) if !entries.is_empty())) {
        let plan_path = dir.join("plan.json");
        if plan_path.is_file()
            && let Ok(bytes) = read_bounded(&plan_path, MAX_META_BYTES)
            && let Ok(plan) = serde_json::from_slice::<PlanFile>(&bytes)
            && !plan.entries.is_empty()
        {
            if items.len() >= MAX_ITEMS {
                items.remove(0);
                if !times.is_empty() {
                    times.remove(0);
                }
            }
            items.push(Item::Plan(plan.entries));
            times.push(Stamp::default());
        }
    }

    let draft = if include_draft {
        let draft_path = dir.join("draft.json");
        if draft_path.is_file() {
            read_bounded(&draft_path, MAX_DRAFT_BYTES).ok().and_then(|bytes| serde_json::from_slice::<StoredDraft>(&bytes).ok()).unwrap_or_default()
        } else {
            StoredDraft::default()
        }
    } else {
        StoredDraft::default()
    };

    let id = if is_safe_segment(&meta.id) { meta.id } else { new_conversation_id() };
    let disk_stamp = ActiveStamp { id: id.clone(), updated_at: meta.updated_at, write_tag: meta.write_tag };
    Ok(LoadedConversation {
        id,
        disk_stamp,
        created_at: meta.created_at,
        agent_id: meta.agent_id,
        model: meta.model,
        mode: meta.mode,
        config_choices: meta.config_choices,
        session_id: meta.session_id,
        session_cwd: meta.session_cwd,
        session_agent_id: meta.session_agent_id,
        agent_base_url: meta.agent_base_url,
        design_fingerprint: meta.design_fingerprint,
        items,
        times,
        draft,
    })
}

fn item_to_stored(item: &Item, assets_dir: &Path, existing_assets_dir: Option<&Path>) -> Result<StoredItem, String> {
    Ok(match item {
        Item::User { text, image, pictures, context, files, quotes } => {
            let mut stored_pics = Vec::with_capacity(pictures.len());
            for pic in pictures {
                if let Some(asset) = persist_asset(assets_dir, existing_assets_dir, pic.bytes())? {
                    stored_pics.push(StoredPicture { asset, note: pic.note().to_string(), view: pic.is_view() });
                }
            }
            StoredItem::User {
                text: text.clone(),
                image: *image,
                pictures: stored_pics,
                context: StoredContext::from_context(context),
                files: files.clone(),
                quotes: quotes.iter().map(StoredQuotePill::from).collect(),
            }
        }
        Item::Agent { thought, text } => StoredItem::Agent { thought: *thought, text: text.clone() },
        Item::Tool { id, title, kind, status, input, output } => StoredItem::Tool {
            id: id.clone(),
            title: title.clone(),
            kind: kind.clone(),
            status: status.map(StoredToolStatus::from),
            input: input.clone(),
            output: output.clone(),
        },
        Item::Plan(entries) => StoredItem::Plan { entries: entries.clone() },
        Item::Permission { key, title, options, answer, plan } => StoredItem::Permission {
            key: *key,
            title: title.clone(),
            options: options.iter().map(|o| StoredPermissionOption { id: o.id.clone(), name: o.name.clone(), kind: o.kind.clone() }).collect(),
            answer: answer.clone(),
            plan: plan.clone(),
        },
        Item::Approval { id, title, tool, answer } => StoredItem::Approval { id: *id, title: title.clone(), tool: tool.clone(), answer: *answer },
        Item::Changes { steps, summary, features, undone, .. } => {
            StoredItem::Changes { steps: *steps, summary: summary.clone(), features: features.clone(), undone: *undone }
        }
        Item::Notice { text, error } => StoredItem::Notice { text: text.clone(), error: *error },
    })
}

fn stored_to_item(item: StoredItem, assets_dir: &Path) -> Option<Item> {
    Some(match item {
        StoredItem::User { text, image, pictures, context, files, quotes } => {
            let mut restored_pics = Vec::new();
            for pic in pictures {
                if !is_safe_segment(&pic.asset) {
                    continue;
                }
                let path = assets_dir.join(&pic.asset);
                if let Ok(bytes) = read_bounded(&path, MAX_PICTURE_BYTES as u64)
                    && !bytes.is_empty()
                {
                    restored_pics.push(Picture::from_stored(bytes, pic.note, pic.view));
                }
            }
            Item::User {
                text,
                image,
                pictures: restored_pics,
                context: context.into_context(),
                files,
                quotes: quotes.into_iter().map(QuotePill::from).collect(),
            }
        }
        StoredItem::Agent { thought, text } => Item::Agent { thought, text },
        StoredItem::Tool { id, title, kind, status, input, output } => {
            // A tool call that was mid-flight when the app closed/updated is no longer running.
            let status = match status.map(ToolStatus::from) {
                Some(ToolStatus::Pending | ToolStatus::InProgress) => Some(ToolStatus::Failed),
                other => other,
            };
            Item::Tool { id, title, kind, status, input, output }
        }
        StoredItem::Plan { entries } => Item::Plan(entries),
        StoredItem::Permission { key, title, options, answer, plan } => {
            // An unanswered permission question belongs to an ended process: mark it cancelled so
            // restored UI never displays stale interactive buttons for a dead backend.
            let answer = answer.or_else(|| Some("Cancelled".to_string()));
            Item::Permission {
                key,
                title,
                options: options.into_iter().map(|o| PermissionOption { id: o.id, name: o.name, kind: o.kind }).collect(),
                answer,
                plan,
            }
        }
        StoredItem::Approval { id, title, tool, answer } => {
            // Likewise, an unanswered SolidCraft approval is resolved as declined on restore.
            Item::Approval { id, title, tool, answer: answer.or(Some(false)) }
        }
        StoredItem::Changes { steps, summary, features, undone } => {
            // Historical changes cannot be undone across sessions; empty Revisions keep Undo hidden.
            let dummy = Revision::of(&Arc::new(()));
            Item::Changes { steps, summary, features, revision: dummy.clone(), history: dummy, undone }
        }
        StoredItem::Notice { text, error } => Item::Notice { text, error },
    })
}

fn persist_asset(assets_dir: &Path, existing_assets_dir: Option<&Path>, bytes: &[u8]) -> Result<Option<String>, String> {
    if bytes.is_empty() || bytes.len() > MAX_PICTURE_BYTES {
        return Ok(None);
    }
    create_private_dir_all(assets_dir).map_err(|e| format!("create assets folder: {e}"))?;
    let digest = Sha256::digest(bytes);
    let mut name = String::with_capacity(36);
    for byte in digest.iter().take(16) {
        use std::fmt::Write;
        let _ = write!(&mut name, "{byte:02x}");
    }
    name.push('.');
    name.push_str(sniff_image_ext(bytes));
    let target = assets_dir.join(&name);
    if !target.is_file() {
        let linked = existing_assets_dir
            .map(|existing| existing.join(&name))
            .is_some_and(|existing| existing.is_file() && fs::hard_link(&existing, &target).is_ok());
        if !linked {
            write_private_staged(&target, bytes).map_err(|e| format!("write asset {name}: {e}"))?;
        }
    }
    Ok(Some(name))
}

fn sniff_image_ext(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "gif"
    } else if bytes.len() >= 12 && bytes.get(0..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        "bin"
    }
}

fn read_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    if meta.len() > max_bytes {
        return Err(format!("{} exceeds size limit ({} > {max_bytes})", path.display(), meta.len()));
    }
    fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))
}

fn read_meta_stamp(dir: &Path) -> Option<ActiveStamp> {
    let bytes = read_bounded(&dir.join("meta.json"), MAX_META_BYTES).ok()?;
    let meta = serde_json::from_slice::<MetaFile>(&bytes).ok()?;
    is_safe_segment(&meta.id).then_some(ActiveStamp { id: meta.id, updated_at: meta.updated_at, write_tag: meta.write_tag })
}

fn read_meta_id(dir: &Path) -> Option<String> {
    read_meta_stamp(dir).map(|s| s.id)
}

fn unique_archive_dir(archive_root: &Path, base_id: &str) -> PathBuf {
    let first = archive_root.join(base_id);
    if !first.exists() {
        return first;
    }
    for n in 2..1000 {
        let candidate = archive_root.join(format!("{base_id}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    archive_root.join(new_conversation_id())
}

fn recover_pending_prev(key_dir: &Path) {
    let active_dir = key_dir.join("active");
    if !active_dir.is_dir() {
        let prev_dir = key_dir.join(".active-prev");
        if prev_dir.is_dir() {
            let _ = fs::rename(&prev_dir, &active_dir);
        }
    }
}

fn active_owned_by(active_dir: &Path, expected: Option<&ActiveStamp>) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    !expected.id.is_empty() && read_meta_stamp(active_dir).as_ref() == Some(expected)
}

fn active_dir_has_content(active_dir: &Path) -> bool {
    let non_empty_file = |name: &str| fs::metadata(active_dir.join(name)).map(|m| m.len() > 0).unwrap_or(false);
    if non_empty_file("transcript.jsonl") || non_empty_file("draft.json") || non_empty_file("plan.json") {
        return true;
    }
    let assets_dir = active_dir.join("assets");
    assets_dir.is_dir() && fs::read_dir(&assets_dir).ok().and_then(|mut it| it.next()).is_some()
}

fn summarize_transcript_file(transcript_path: &Path) -> (String, usize) {
    let Ok(raw) = read_bounded(transcript_path, MAX_TRANSCRIPT_BYTES) else {
        return (String::new(), 0);
    };
    let text = String::from_utf8_lossy(&raw);
    let mut title = String::new();
    let mut message_count = 0usize;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(parsed) = serde_json::from_str::<TranscriptLine>(trimmed)
            && let StoredItem::User { text, .. } = parsed.item
        {
            message_count = message_count.saturating_add(1);
            if title.is_empty() {
                let compact = compact_whitespace(&text);
                if !compact.is_empty() {
                    title = truncate_chars(&compact, MAX_TITLE_CHARS);
                }
            }
        }
    }
    (title, message_count)
}

/// Ensure an archived folder has a readable `meta.json` (synthesizing one from `transcript.jsonl`
/// if `meta.json` was missing, empty, or corrupt on disk) so it appears in Previous chats and can
/// be restored cleanly.
fn ensure_archive_meta(dir: &Path, fallback_id: &str) -> Result<(), String> {
    if read_meta_id(dir).is_some() {
        return Ok(());
    }
    let (title, message_count) = summarize_transcript_file(&dir.join("transcript.jsonl"));
    let now = unix_ms_now();
    let meta = MetaFile {
        version: STORE_VERSION,
        id: fallback_id.to_string(),
        title,
        created_at: now,
        updated_at: now,
        write_tag: Some(new_write_tag()),
        message_count,
        agent_id: None,
        model: String::new(),
        mode: String::new(),
        config_choices: BTreeMap::new(),
        session_id: None,
        session_cwd: None,
        session_agent_id: None,
        agent_base_url: None,
        design_fingerprint: None,
    };
    let bytes = serde_json::to_vec_pretty(&meta).map_err(|e| format!("encode recovered meta.json: {e}"))?;
    write_private_atomic(&dir.join("meta.json"), &bytes).map_err(|e| format!("write recovered meta.json: {e}"))
}

/// Whether `archive/<id>/` holds a version of the chat that this program neither loaded nor wrote:
/// another program archived it, and it must be neither replaced nor removed.
fn archived_by_another(archive_root: &Path, id: &str, expected: Option<&ActiveStamp>) -> bool {
    let dir = archive_root.join(id);
    is_safe_segment(id) && dir.is_dir() && !active_owned_by(&dir, expected)
}

/// Move an existing `active/` folder into `key_dir/archive/` unless it still matches
/// `expected_owner` (same valid `meta.json` id, `updated_at`, and `write_tag`) or holds no
/// conversation content.
///
/// Moving `active/` via `fs::rename` (with copy+remove fallback across filesystems) leaves no
/// stale `active/` behind if a subsequent save fails, preventing repeated retries from creating
/// duplicate archive entries. When the moved folder has a valid id, it takes a free folder name
/// under `archive/` so another version of the same id (for example, a design saved over twice) is
/// never overwritten. Returns the archived conversation id if a folder was moved to `archive/`.
fn preserve_existing_active_to_archive(key_dir: &Path, expected_owner: Option<&ActiveStamp>) -> Result<Option<String>, String> {
    recover_pending_prev(key_dir);
    let existing_active = key_dir.join("active");
    if !existing_active.is_dir() {
        return Ok(None);
    }
    if active_owned_by(&existing_active, expected_owner) {
        return Ok(None);
    }
    if !active_dir_has_content(&existing_active) {
        return Ok(None);
    }
    let archive_root = key_dir.join("archive");
    create_private_dir_all(&archive_root).map_err(|e| format!("create archive folder: {e}"))?;
    let staged = archive_root.join(format!(".preserve-tmp-{}-{}", std::process::id(), NEXT_CONV_SEQ.fetch_add(1, Ordering::Relaxed)));
    if staged.exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    let moved_from_active = if fs::rename(&existing_active, &staged).is_ok() {
        true
    } else {
        if let Err(e) = copy_dir_recursive(&existing_active, &staged) {
            let _ = fs::remove_dir_all(&staged);
            return Err(e);
        }
        false
    };
    let rollback = || {
        if moved_from_active {
            // `staged` is the only copy of `active/`; move it back instead of deleting it.
            let _ = fs::rename(&staged, &existing_active);
        } else {
            let _ = fs::remove_dir_all(&staged);
        }
    };
    if let Some(archive_id) = read_meta_id(&staged) {
        // Another version of this chat is archived already (a design saved over twice): both stay.
        let target = unique_archive_dir(&archive_root, &archive_id);
        if let Err(e) = replace_dir_staged_preserving_source(&staged, &target) {
            rollback();
            return Err(e);
        }
        if !moved_from_active {
            let _ = fs::remove_dir_all(&existing_active);
        }
        return Ok(Some(archive_id));
    }
    let fallback_id = new_conversation_id();
    let target = unique_archive_dir(&archive_root, &fallback_id);
    let final_id = target.file_name().and_then(|n| n.to_str()).unwrap_or(&fallback_id).to_string();
    if let Err(e) = ensure_archive_meta(&staged, &final_id) {
        rollback();
        return Err(e);
    }
    if let Err(e) = fs::rename(&staged, &target) {
        rollback();
        return Err(format!("could not commit preserved archive folder: {e}"));
    }
    if !moved_from_active {
        let _ = fs::remove_dir_all(&existing_active);
    }
    sync_dir(&archive_root);
    Ok(Some(final_id))
}

fn merge_key_dir_move(src_dir: &Path, dst_dir: &Path) -> Result<(), String> {
    if !dst_dir.exists() {
        if let Some(parent) = dst_dir.parent() {
            create_private_dir_all(parent).map_err(|e| format!("create parent folder: {e}"))?;
        }
        if fs::rename(src_dir, dst_dir).is_ok() {
            return Ok(());
        }
    }
    // Destination already exists or rename crossed filesystems: archive any prior active chat at
    // `dst_dir` before merging incoming active & archives so prior history is never lost.
    let src_active = src_dir.join("active");
    if src_active.is_dir() {
        preserve_existing_active_to_archive(dst_dir, None)?;
        let dst_active = dst_dir.join("active");
        let staged = dst_dir.join(".active-merge-tmp");
        if staged.exists() {
            let _ = fs::remove_dir_all(&staged);
        }
        copy_dir_recursive(&src_active, &staged)?;
        replace_dir_staged(&staged, &dst_active)?;
    }
    let src_archive = src_dir.join("archive");
    if src_archive.is_dir() {
        let dst_archive = dst_dir.join("archive");
        create_private_dir_all(&dst_archive).map_err(|e| format!("create archive folder: {e}"))?;
        let entries = fs::read_dir(&src_archive).map_err(|e| format!("read {}: {e}", src_archive.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("archive dir entry: {e}"))?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_safe_segment(name) {
                continue;
            }
            let target = unique_archive_dir(&dst_archive, name);
            copy_dir_recursive(&path, &target)?;
        }
    }
    let _ = fs::remove_dir_all(src_dir);
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    create_private_dir_all(dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
    let entries = fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
        let file_type = entry.file_type().map_err(|e| format!("file type: {e}"))?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if file_type.is_file() {
            let bytes = fs::read(&src_path).map_err(|e| format!("read {}: {e}", src_path.display()))?;
            write_private_staged(&dst_path, &bytes).map_err(|e| format!("copy {}: {e}", dst_path.display()))?;
        }
    }
    sync_dir(dst);
    Ok(())
}

fn compact_whitespace(s: &str) -> String {
    let mut out = String::new();
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let prefix: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{prefix}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("solidcraft-agent-chat-store-{tag}-{}-{}", std::process::id(), new_conversation_id()));
        let _ = fs::remove_dir_all(&dir);
        (Store::new(dir.clone()), dir)
    }

    fn sample_snapshot(id: &str, user_text: &str, updated_at: u64) -> ConversationSnapshot {
        let png = b"\x89PNG\r\n\x1a\nfake-png-bytes".to_vec();
        let mut config_choices = BTreeMap::new();
        config_choices.insert("reasoning_effort".into(), "high".into());
        ConversationSnapshot {
            id: id.into(),
            expected_active: None,
            created_at: updated_at.saturating_sub(5000),
            updated_at,
            agent_id: Some("antigravity".into()),
            model: "gemini-4-neon".into(),
            mode: "edit".into(),
            config_choices,
            session_id: Some("sess-123".into()),
            session_cwd: Some("/work".into()),
            session_agent_id: Some("antigravity".into()),
            agent_base_url: None,
            design_fingerprint: Some("fp-abc".into()),
            items: vec![
                Item::User {
                    text: user_text.into(),
                    image: true,
                    pictures: vec![Picture::from_stored(png, "view.png".into(), true)],
                    context: Context {
                        items: vec![ContextEntry {
                            kind: ContextKind::Face_Or_Element_Test_Helper(),
                            label: "Top face".into(),
                            detail: "Planar face".into(),
                            sels: Vec::new(),
                            names: vec!["face:1".into()],
                            vertex_document: None,
                            group: 1,
                            cut: None,
                            attached: true,
                        }],
                        omitted: 0,
                        groups: vec![(1, "Top face".into())],
                    },
                    files: vec!["spec.pdf".into()],
                    quotes: vec![QuotePill { id: 1, label: "quote".into(), full_text: "full quoted text".into() }],
                },
                Item::Agent { thought: true, text: "thinking...".into() },
                Item::Tool {
                    id: "t1".into(),
                    title: "Extrude".into(),
                    kind: "edit".into(),
                    status: Some(ToolStatus::InProgress),
                    input: Some(serde_json::json!({"distance": 12.0})),
                    output: Some("ok".into()),
                },
                Item::Plan(vec![("Sketch".into(), "completed".into()), ("Fillet".into(), "in_progress".into())]),
                Item::Permission {
                    key: 7,
                    title: "Allow tool?".into(),
                    options: vec![PermissionOption { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() }],
                    answer: None,
                    plan: None,
                },
                Item::Approval { id: 9, title: "Save file?".into(), tool: "file.save".into(), answer: None },
                Item::Changes {
                    steps: 2,
                    summary: vec!["Added Extrude 1".into()],
                    features: vec![42],
                    revision: Revision::of(&Arc::new(())),
                    history: Revision::of(&Arc::new(())),
                    undone: false,
                },
                Item::Agent { thought: false, text: "Done!".into() },
                Item::Notice { text: "Heads up".into(), error: false },
            ],
            times: vec![Stamp { at: 1_700_000_000_000.0, took: None }],
            draft: StoredDraft {
                input: "next step...".into(),
                attach_view: true,
                attach_selection: false,
                quotes: vec![StoredQuotePill { id: 2, label: "q2".into(), full_text: "quoted draft".into() }],
                pending_texts: vec!["queued follow-up".into()],
                pending_messages: vec![StoredPending {
                    text: "queued follow-up".into(),
                    image: true,
                    context: StoredContext {
                        items: vec![StoredContextEntry {
                            kind: StoredContextKind::Element,
                            label: "Bottom face".into(),
                            detail: "Planar".into(),
                            names: vec!["face:2".into()],
                            group: 1,
                            attached: true,
                        }],
                        omitted: 0,
                        groups: vec![(1, "Bottom face".into())],
                    },
                    quotes: vec![StoredQuotePill { id: 3, label: "q3".into(), full_text: "quoted pending".into() }],
                }],
            },
        }
    }

    trait ContextKindTestExt {
        #[allow(non_snake_case)]
        fn Face_Or_Element_Test_Helper() -> ContextKind {
            ContextKind::Element
        }
    }
    impl ContextKindTestExt for ContextKind {}

    #[test]
    fn round_trip_preserves_transcript_assets_draft_and_normalizes_inflight_state() {
        let (store, dir) = temp_store("roundtrip");
        let key = StoreKey::design("/tmp/bracket.sc").unwrap();
        let snap = sample_snapshot("conv-1", "Make a water bottle opener", 1_700_000_010_000);
        store.save_active(&key, &snap).unwrap();

        let loaded = store.load_active(&key).unwrap().expect("loaded");
        assert_eq!(loaded.id, "conv-1");
        assert_eq!(loaded.agent_id.as_deref(), Some("antigravity"));
        assert_eq!(loaded.model, "gemini-4-neon");
        assert_eq!(loaded.mode, "edit");
        assert_eq!(loaded.config_choices.get("reasoning_effort").map(String::as_str), Some("high"));
        assert_eq!(loaded.session_id.as_deref(), Some("sess-123"));
        assert_eq!(loaded.design_fingerprint.as_deref(), Some("fp-abc"));
        assert_eq!(loaded.items.len(), snap.items.len());
        assert_eq!(loaded.draft.input, "next step...");
        assert!(loaded.draft.pending_texts.is_empty(), "pending text must not be duplicated alongside pending_messages");
        assert_eq!(loaded.draft.pending_messages.len(), 1);
        assert_eq!(loaded.draft.pending_messages[0].text, "queued follow-up");

        match &loaded.items[0] {
            Item::User { text, pictures, context, files, quotes, .. } => {
                assert_eq!(text, "Make a water bottle opener");
                assert_eq!(pictures.len(), 1);
                assert_eq!(pictures[0].note(), "view.png");
                assert!(pictures[0].is_view());
                assert_eq!(context.items.len(), 1);
                assert_eq!(context.items[0].names, vec!["face:1"]);
                assert_eq!(files, &vec!["spec.pdf".to_string()]);
                assert_eq!(quotes.len(), 1);
            }
            other => panic!("expected user item, got {other:?}"),
        }
        // In-flight tool, permission, and approval are normalized so restored UI never hangs.
        assert!(matches!(&loaded.items[2], Item::Tool { status: Some(ToolStatus::Failed), .. }));
        assert!(matches!(&loaded.items[4], Item::Permission { answer: Some(_), .. }));
        assert!(matches!(&loaded.items[5], Item::Approval { answer: Some(false), .. }));
        assert!(matches!(&loaded.items[6], Item::Changes { steps: 2, undone: false, .. }));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_transcript_line_is_skipped_without_losing_good_messages() {
        let (store, dir) = temp_store("corrupt");
        let key = StoreKey::design("/tmp/corrupt.sc").unwrap();
        let snap = sample_snapshot("conv-c", "Good prompt", 100);
        store.save_active(&key, &snap).unwrap();

        let transcript = key.dir(&dir).join("active").join("transcript.jsonl");
        let mut content = fs::read_to_string(&transcript).unwrap();
        content.insert_str(0, "{not valid json}\n");
        fs::write(&transcript, content).unwrap();

        let loaded = store.load_active(&key).unwrap().expect("loaded");
        assert_eq!(loaded.items.len(), snap.items.len());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_as_copies_active_chat_and_keeps_archives_on_original() {
        let (store, dir) = temp_store("saveas");
        let v1 = StoreKey::design("/tmp/opener-v1.sc").unwrap();
        let v2 = StoreKey::design("/tmp/opener-v2.sc").unwrap();

        let old = sample_snapshot("conv-old", "First attempt", 100);
        store.archive_active(&v1, &old).unwrap();

        let active = sample_snapshot("conv-active", "Second attempt", 200);
        store.save_active(&v1, &active).unwrap();

        store.copy_active_to(&v1, &v2).unwrap();

        assert_eq!(store.list_archives(&v1).len(), 1);
        assert!(store.list_archives(&v2).is_empty(), "Save As keeps archived chats on v1 only");
        assert_eq!(store.load_active(&v1).unwrap().unwrap().id, "conv-active");
        assert_eq!(store.load_active(&v2).unwrap().unwrap().id, "conv-active");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_list_restore_and_delete_round_trip() {
        let (store, dir) = temp_store("archive");
        let key = StoreKey::design("/tmp/part.sc").unwrap();

        let first = sample_snapshot("conv-a", "Older chat", 1000);
        store.archive_active(&key, &first).unwrap();

        let mut second = sample_snapshot("conv-b", "Newer chat", 2000);
        second.expected_active = store.save_active(&key, &second).unwrap();

        let archives = store.list_archives(&key);
        assert_eq!(archives.len(), 1);
        assert_eq!(archives[0].id, "conv-a");
        assert_eq!(archives[0].title, "Older chat");

        // Restoring older chat archives the current active one first so nothing is lost.
        let restored = store.restore_archive(&key, "conv-a", Some(&second)).unwrap().expect("restored");
        assert_eq!(restored.id, "conv-a");

        let archives_after = store.list_archives(&key);
        assert_eq!(archives_after.len(), 1);
        assert_eq!(archives_after[0].id, "conv-b");

        store.delete_archive(&key, "conv-b").unwrap();
        assert!(store.list_archives(&key).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsaved_recovery_handoff_and_first_save_promotion() {
        let (store, dir) = temp_store("unsaved");
        let u1 = StoreKey::unsaved("rec-1").unwrap();
        let archived = sample_snapshot("conv-old", "Draft chat 1", 100);
        store.archive_active(&u1, &archived).unwrap();
        let current = sample_snapshot("conv-cur", "Draft chat 2", 200);
        store.save_active(&u1, &current).unwrap();

        store.move_unsaved("rec-1", "rec-2").unwrap();
        assert!(store.load_active(&u1).unwrap().is_none());
        let u2 = StoreKey::unsaved("rec-2").unwrap();
        assert_eq!(store.load_active(&u2).unwrap().unwrap().id, "conv-cur");

        store.promote_unsaved("rec-2", "/tmp/promoted.sc").unwrap();
        assert!(store.load_active(&u2).unwrap().is_none());
        let saved = StoreKey::design("/tmp/promoted.sc").unwrap();
        assert_eq!(store.load_active(&saved).unwrap().unwrap().id, "conv-cur");
        assert_eq!(store.list_archives(&saved).len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unsafe_ids() {
        assert!(StoreKey::unsaved("../escape").is_none());
        assert!(StoreKey::unsaved(".hidden").is_none());
        assert!(StoreKey::unsaved("a/b").is_none());
        let (store, dir) = temp_store("unsafe");
        assert!(store.delete_archive(&StoreKey::Shared, "../escape").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn draft_defaults_and_non_default_toggles_are_preserved() {
        let def = StoredDraft::default();
        assert!(def.attach_selection);
        assert!(!def.attach_view);
        assert!(def.is_empty());

        let (store, dir) = temp_store("draft-toggles");
        let key = StoreKey::design("/tmp/toggles.sc").unwrap();
        let mut snap = sample_snapshot("conv-t", "Hello", 1000);
        snap.items.clear();
        snap.times.clear();
        snap.draft = StoredDraft { attach_view: true, attach_selection: false, ..StoredDraft::default() };
        assert!(!snap.draft.is_empty());
        let stamp = store.save_active(&key, &snap).unwrap().expect("saved stamp");

        let loaded = store.load_active(&key).unwrap().expect("draft-only toggles loaded");
        assert!(loaded.draft.attach_view);
        assert!(!loaded.draft.attach_selection);

        store.clear_active_draft(&key, Some(&stamp)).unwrap();
        assert!(store.load_active(&key).unwrap().is_none());

        // Mismatched conversation ID must NOT clear another instance's active draft.
        let mut snap2 = sample_snapshot("conv-other", "Other", 2000);
        snap2.items.clear();
        snap2.times.clear();
        snap2.draft = StoredDraft { input: "newer instance draft".into(), ..StoredDraft::default() };
        store.save_active(&key, &snap2).unwrap();
        let stale = ActiveStamp { id: "conv-stale".into(), updated_at: 1000, write_tag: None };
        store.clear_active_draft(&key, Some(&stale)).unwrap();
        let still_there = store.load_active(&key).unwrap().expect("newer instance draft preserved");
        assert_eq!(still_there.draft.input, "newer instance draft");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restores_plan_json_when_transcript_has_no_plan_and_bounds_draft_size() {
        let (store, dir) = temp_store("plan-and-draft-bound");
        let key = StoreKey::design("/tmp/plan-bound.sc").unwrap();
        let snap = sample_snapshot("conv-p", "Make a gear", 1000);
        store.save_active(&key, &snap).unwrap();

        // Simulate transcript retention dropping the earlier Item::Plan while plan.json survives.
        let active_dir = key.dir(&dir).join("active");
        let raw_transcript = fs::read_to_string(active_dir.join("transcript.jsonl")).unwrap();
        let without_plan: String = raw_transcript.lines().filter(|l| !l.contains("\"type\":\"plan\"")).map(|l| format!("{l}\n")).collect();
        fs::write(active_dir.join("transcript.jsonl"), without_plan).unwrap();

        let loaded = store.load_active(&key).unwrap().expect("loaded");
        assert!(
            loaded.items.iter().any(|i| matches!(i, Item::Plan(entries) if entries.len() == 2)),
            "plan.json must be restored when transcript retention removed Item::Plan"
        );

        // Large Unicode queued draft fits cleanly inside `MAX_DRAFT_BYTES` without dropping messages,
        // and any draft exceeding an explicit byte cap returns an error instead of silently dropping work.
        let mut big_draft = StoredDraft::default();
        for i in 0..11 {
            big_draft.pending_messages.push(StoredPending {
                text: format!("msg-{i}-{}", "🚀".repeat(10_000)),
                image: false,
                context: StoredContext::default(),
                quotes: Vec::new(),
            });
        }
        let encoded = encode_bounded_draft(&big_draft, usize::try_from(MAX_DRAFT_BYTES).unwrap()).expect("11 unicode queued msgs fit");
        let decoded: StoredDraft = serde_json::from_slice(&encoded).expect("valid json");
        assert_eq!(decoded.pending_messages.len(), 11);
        assert!(decoded.pending_texts.is_empty());
        assert!(encode_bounded_draft(&big_draft, 1_000).is_err(), "oversized draft must return Err rather than silently dropping work");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_as_copy_archives_existing_destination_active_chat() {
        let (store, dir) = temp_store("save-as-preserve");
        let v1 = StoreKey::design("/tmp/v1-preserve.sc").unwrap();
        let v2 = StoreKey::design("/tmp/v2-preserve.sc").unwrap();

        let src = sample_snapshot("conv-v1", "From v1", 1000);
        let existing_dst = sample_snapshot("conv-v2-old", "Prior v2 chat", 900);
        store.save_active(&v1, &src).unwrap();
        store.save_active(&v2, &existing_dst).unwrap();

        store.copy_active_to(&v1, &v2).unwrap();
        let v2_active = store.load_active(&v2).unwrap().expect("v2 active");
        assert_eq!(v2_active.id, "conv-v1");
        let v2_archives = store.list_archives(&v2);
        assert_eq!(v2_archives.len(), 1);
        assert_eq!(v2_archives[0].id, "conv-v2-old");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bound_encoded_lines_keeps_newest_suffix_within_limit() {
        let lines = vec![b"line-1\n".to_vec(), b"line-2\n".to_vec(), b"line-3\n".to_vec()];
        let bounded = bound_encoded_lines(&lines, 14);
        assert_eq!(bounded, b"line-2\nline-3\n");
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_paths_with_literal_backslashes_do_not_collide() {
        let a = StoreKey::design("/tmp/a\\b.sc").unwrap();
        let b = StoreKey::design("/tmp/a/b.sc").unwrap();
        assert_ne!(a, b);
    }

    #[cfg(unix)]
    #[test]
    fn unix_conversation_files_and_dirs_are_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let (store, dir) = temp_store("unix-perms");
        let key = StoreKey::design("/tmp/private.sc").unwrap();
        let snap = sample_snapshot("conv-priv", "Secret CAD notes", 1000);
        store.save_active(&key, &snap).unwrap();
        let key_dir = key.dir(&dir);
        let active_dir = key_dir.join("active");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&key_dir), 0o700);
        assert_eq!(mode(&active_dir), 0o700);
        assert_eq!(mode(&key_dir.join("context.json")), 0o600);
        assert_eq!(mode(&active_dir.join("meta.json")), 0o600);
        assert_eq!(mode(&active_dir.join("transcript.jsonl")), 0o600);
        assert_eq!(mode(&active_dir.join("plan.json")), 0o600);
        assert_eq!(mode(&active_dir.join("draft.json")), 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_active_draft_only_updates_draft_without_rewriting_transcript_or_assets() {
        let (store, dir) = temp_store("draft-only");
        let key = StoreKey::design("/tmp/draft-only.sc").unwrap();
        let mut snap = sample_snapshot("conv-draft", "Keep transcript untouched", 1000);
        let png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 1, 2, 3, 4];
        snap.items.push(Item::User {
            text: "with picture".into(),
            image: true,
            pictures: vec![Picture::shared(Arc::new(png), "view", true)],
            context: Context::default(),
            files: Vec::new(),
            quotes: Vec::new(),
        });
        snap.times.push(Stamp::default());
        let stamp = store.save_active(&key, &snap).unwrap().expect("saved stamp");

        let active_dir = key.dir(&dir).join("active");
        let transcript_path = active_dir.join("transcript.jsonl");
        let transcript_before = fs::read(&transcript_path).unwrap();
        let draft = StoredDraft { input: "updated composer draft".into(), ..Default::default() };
        assert!(store.save_active_draft_only(&key, Some(&stamp), &draft).unwrap());
        assert_eq!(fs::read(&transcript_path).unwrap(), transcript_before);
        let loaded = store.load_active(&key).unwrap().unwrap();
        assert_eq!(loaded.draft.input, "updated composer draft");
        assert_eq!(loaded.items.len(), snap.items.len());

        // Clearing the draft removes draft.json while preserving the transcript-backed active dir.
        assert!(store.save_active_draft_only(&key, Some(&stamp), &StoredDraft::default()).unwrap());
        assert!(!active_dir.join("draft.json").exists());
        assert!(transcript_path.is_file());

        // Foreign conv_id returns Ok(false) without clobbering.
        let other = ActiveStamp { id: "other-conv".into(), updated_at: 1000, write_tag: None };
        assert!(!store.save_active_draft_only(&key, Some(&other), &draft).unwrap());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_active_and_archive_active_preserve_foreign_and_unreadable_active_chats() {
        let (store, dir) = temp_store("ownership-rule");
        let key = StoreKey::design("/tmp/ownership.sc").unwrap();

        // 1. Foreign conversation on disk (e.g. second instance or Assistant following into a
        //    design that already had its own chat) must be archived before replacing `active/`.
        let first = sample_snapshot("conv-first", "Original design chat", 1000);
        store.save_active(&key, &first).unwrap();

        let second = sample_snapshot("conv-second", "Following or second-instance chat", 2000);
        store.save_active(&key, &second).unwrap();

        assert_eq!(store.load_active(&key).unwrap().unwrap().id, "conv-second");
        let archives = store.list_archives(&key);
        assert_eq!(archives.len(), 1);
        assert_eq!(archives[0].id, "conv-first");
        assert_eq!(archives[0].title, "Original design chat");

        // 2. Unreadable / empty `meta.json` (e.g. simulated power cut) with intact
        //    `transcript.jsonl` must NEVER be deleted by `save_active`, `save_active_draft_only`,
        //    `clear_active_draft`, or `archive_active`: it is archived with synthesized metadata.
        let key_corrupt = StoreKey::design("/tmp/powercut.sc").unwrap();
        let intact = sample_snapshot("conv-intact", "Keep this transcript after power cut", 3000);
        let intact_stamp = store.save_active(&key_corrupt, &intact).unwrap().expect("intact stamp");
        let active_dir = key_corrupt.dir(&dir).join("active");
        fs::write(active_dir.join("meta.json"), b"").unwrap();

        // Draft-only save and clear must refuse to overwrite/delete an unreadable `active/`.
        let draft = StoredDraft { input: "x".into(), ..Default::default() };
        assert!(!store.save_active_draft_only(&key_corrupt, Some(&intact_stamp), &draft).unwrap());
        store.clear_active_draft(&key_corrupt, Some(&intact_stamp)).unwrap();
        assert!(active_dir.join("transcript.jsonl").is_file());

        // Saving a new draft-only conversation archives the unreadable `active/` with a readable meta.json.
        let mut typed = sample_snapshot("conv-new-draft", "", 4000);
        typed.items.clear();
        typed.times.clear();
        typed.draft = draft;
        store.save_active(&key_corrupt, &typed).unwrap();
        let recovered_archives = store.list_archives(&key_corrupt);
        assert_eq!(recovered_archives.len(), 1);
        assert_eq!(recovered_archives[0].title, "Keep this transcript after power cut");
        assert_eq!(recovered_archives[0].message_count, 1);
        let restored = store.restore_archive(&key_corrupt, &recovered_archives[0].id, None).unwrap().expect("restored");
        assert_eq!(restored.items.len(), intact.items.len());

        // 3. Clicking New chat (`archive_active` with an empty snapshot) when `meta.json` is empty
        //    also preserves the intact `transcript.jsonl` into `archive/` instead of deleting it.
        let key_newchat = StoreKey::design("/tmp/powercut-newchat.sc").unwrap();
        store.save_active(&key_newchat, &intact).unwrap();
        fs::write(key_newchat.dir(&dir).join("active").join("meta.json"), b"").unwrap();
        let mut empty_snap = sample_snapshot("conv-blank", "", 5000);
        empty_snap.items.clear();
        empty_snap.times.clear();
        empty_snap.draft = StoredDraft::default();
        store.archive_active(&key_newchat, &empty_snap).unwrap();
        let preserved = store.list_archives(&key_newchat);
        assert_eq!(preserved.len(), 1);
        assert_eq!(preserved[0].title, "Keep this transcript after power cut");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn move_design_through_symlinked_folder_preserves_active_and_archives_after_rename() {
        use std::os::unix::fs::symlink;
        let (store, dir) = temp_store("symlink-rename");
        let real_folder = dir.join("real_designs");
        let link_folder = dir.join("linked_designs");
        fs::create_dir_all(&real_folder).unwrap();
        symlink(&real_folder, &link_folder).unwrap();

        let old_real = real_folder.join("bracket.sc");
        let new_real = real_folder.join("bracket-v2.sc");
        fs::write(&old_real, b"design").unwrap();

        let old_via_link = link_folder.join("bracket.sc").to_string_lossy().into_owned();
        let new_via_link = link_folder.join("bracket-v2.sc").to_string_lossy().into_owned();

        let old_key = StoreKey::design(&old_via_link).unwrap();
        store.archive_active(&old_key, &sample_snapshot("conv-old", "Earlier symlink chat", 1000)).unwrap();
        store.save_active(&old_key, &sample_snapshot("conv-cur", "Current symlink chat", 2000)).unwrap();

        // Rename the file on disk BEFORE calling `move_design` (matching host rename order).
        fs::rename(&old_real, &new_real).unwrap();
        assert!(!old_real.exists());

        store.move_design(&old_via_link, &new_via_link).unwrap();

        let new_key = StoreKey::design(&new_via_link).unwrap();
        assert_eq!(store.load_active(&new_key).unwrap().unwrap().id, "conv-cur");
        let archives = store.list_archives(&new_key);
        assert_eq!(archives.len(), 1);
        assert_eq!(archives[0].id, "conv-old");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn merge_key_dir_move_stops_without_deleting_source_when_archive_is_unreadable() {
        use std::os::unix::fs::PermissionsExt;
        let (store, dir) = temp_store("merge-unreadable-archive");
        let src_key = StoreKey::unsaved("rec-src").unwrap();
        let dst_key = StoreKey::design("/tmp/merge-dst.sc").unwrap();
        store.archive_active(&src_key, &sample_snapshot("conv-src-arch", "Keep me", 1000)).unwrap();
        store.save_active(&dst_key, &sample_snapshot("conv-dst", "Existing dst", 1500)).unwrap();

        let src_dir = src_key.dir(&dir);
        let dst_dir = dst_key.dir(&dir);
        let src_archive = src_dir.join("archive");
        fs::set_permissions(&src_archive, fs::Permissions::from_mode(0o000)).unwrap();
        // Skip permission-denial assertion if running as root where mode 000 is still readable.
        if fs::read_dir(&src_archive).is_err() {
            let err = merge_key_dir_move(&src_dir, &dst_dir);
            assert!(err.is_err(), "unreadable archive folder must return Err");
            assert!(src_dir.is_dir(), "source folder must not be deleted on archive read error");
        }
        let _ = fs::set_permissions(&src_archive, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&dir);
    }
}
