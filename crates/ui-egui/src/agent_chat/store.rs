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
use solidcraft_engine::io::safe_write::write_atomic;

use super::acp::{PermissionOption, ToolStatus};
use super::context::{Context, Entry as ContextEntry, Kind as ContextKind};
use super::times::Stamp;
use super::{Item, MAX_ITEMS, MAX_PICTURE_BYTES, Picture, QuotePill, Revision};

const STORE_VERSION: u32 = 1;
const MAX_TRANSCRIPT_BYTES: u64 = 32 << 20;
const MAX_META_BYTES: u64 = 2 << 20;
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

pub(crate) fn unix_ms_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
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

    fn dir(&self, root: &Path) -> PathBuf {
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
    let resolved = fs::canonicalize(p).unwrap_or_else(|_| lexical_normalize(p));
    let mut s = resolved.to_string_lossy().to_string();
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{stripped}");
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    if cfg!(windows) {
        s = s.replace('\\', "/").to_lowercase();
    } else {
        s = s.replace('\\', "/");
    }
    while s.len() > 1 && s.ends_with('/') && !(cfg!(windows) && s.len() == 3 && s.as_bytes().get(1) == Some(&b':')) {
        s.pop();
    }
    s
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

/// Draft and queued composer state persisted alongside the transcript.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredDraft {
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub attach_view: bool,
    #[serde(default = "default_true")]
    pub attach_selection: bool,
    #[serde(default)]
    pub quotes: Vec<StoredQuotePill>,
    #[serde(default)]
    pub pending_texts: Vec<String>,
}

fn default_true() -> bool {
    true
}

impl StoredDraft {
    pub(crate) fn is_empty(&self) -> bool {
        self.input.trim().is_empty() && self.pending_texts.is_empty() && self.quotes.is_empty()
    }
}

/// Everything captured from an `AgentChat` to persist to disk.
#[derive(Clone)]
pub(crate) struct ConversationSnapshot {
    pub id: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub agent_id: Option<String>,
    pub model: String,
    pub mode: String,
    pub config_choices: BTreeMap<String, String>,
    pub session_id: Option<String>,
    pub session_cwd: Option<String>,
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
    pub created_at: u64,
    pub agent_id: Option<String>,
    pub model: String,
    pub mode: String,
    pub config_choices: BTreeMap<String, String>,
    pub session_id: Option<String>,
    pub session_cwd: Option<String>,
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

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredContextKind {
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

#[derive(Serialize, Deserialize)]
struct StoredContextEntry {
    kind: StoredContextKind,
    label: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    group: u32,
    #[serde(default)]
    attached: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct StoredContext {
    #[serde(default)]
    items: Vec<StoredContextEntry>,
    #[serde(default)]
    omitted: usize,
    #[serde(default)]
    groups: Vec<(u32, String)>,
}

impl StoredContext {
    fn from_context(ctx: &Context) -> Self {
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

    fn into_context(self) -> Context {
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
                    group: e.group,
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
    /// happens only via explicit [`Self::archive_active`] (New chat).
    pub(crate) fn save_active(&self, key: &StoreKey, snapshot: &ConversationSnapshot) -> Result<(), String> {
        if snapshot.is_empty() {
            return Ok(());
        }
        let key_dir = key.dir(&self.root);
        let active_dir = key_dir.join("active");
        write_conversation_dir(&active_dir, snapshot, true)?;
        self.write_context(&key_dir, key, Some(&snapshot.id), snapshot.updated_at)?;
        Ok(())
    }

    /// Load the active conversation for `key`, if one exists on disk.
    pub(crate) fn load_active(&self, key: &StoreKey) -> Result<Option<LoadedConversation>, String> {
        let active_dir = key.dir(&self.root).join("active");
        if !active_dir.is_dir() {
            return Ok(None);
        }
        read_conversation_dir(&active_dir, true).map(Some)
    }

    /// Archive a non-empty conversation under `archive/<conv-id>/` and clear `active/`.
    pub(crate) fn archive_active(&self, key: &StoreKey, snapshot: &ConversationSnapshot) -> Result<Option<ArchiveSummary>, String> {
        let key_dir = key.dir(&self.root);
        let active_dir = key_dir.join("active");
        if !snapshot.has_transcript() {
            if active_dir.exists() {
                let _ = fs::remove_dir_all(&active_dir);
            }
            self.write_context(&key_dir, key, None, snapshot.updated_at)?;
            return Ok(None);
        }
        let archive_id = if is_safe_segment(&snapshot.id) { snapshot.id.clone() } else { new_conversation_id() };
        let archive_dir = unique_archive_dir(&key_dir.join("archive"), &archive_id);
        let final_id = archive_dir.file_name().and_then(|n| n.to_str()).unwrap_or(&archive_id).to_string();
        let mut archived = snapshot.clone();
        archived.id = final_id.clone();
        write_conversation_dir(&archive_dir, &archived, false)?;
        if active_dir.exists() {
            let _ = fs::remove_dir_all(&active_dir);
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
        let loaded = read_conversation_dir(&src_dir, false)?;
        if let Some(cur) = current
            && cur.has_transcript()
        {
            let _ = self.archive_active(key, cur)?;
        }
        let active_dir = key_dir.join("active");
        if active_dir.exists() {
            let _ = fs::remove_dir_all(&active_dir);
        }
        copy_dir_recursive(&src_dir, &active_dir)?;
        let _ = fs::remove_dir_all(&src_dir);
        self.write_context(&key_dir, key, Some(&loaded.id), unix_ms_now())?;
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
    /// active conversation and archived past chats untouched.
    pub(crate) fn copy_active_to(&self, from: &StoreKey, to: &StoreKey) -> Result<(), String> {
        if from == to {
            return Ok(());
        }
        let src_active = from.dir(&self.root).join("active");
        if !src_active.is_dir() {
            return Ok(());
        }
        let dst_dir = to.dir(&self.root);
        let dst_active = dst_dir.join("active");
        if dst_active.exists() {
            let _ = fs::remove_dir_all(&dst_active);
        }
        copy_dir_recursive(&src_active, &dst_active)?;
        let active_id = read_meta_id(&dst_active);
        self.write_context(&dst_dir, to, active_id.as_deref(), unix_ms_now())?;
        Ok(())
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
        fs::create_dir_all(key_dir).map_err(|e| format!("could not create chat folder: {e}"))?;
        let context = ContextFile {
            version: STORE_VERSION,
            kind: key.kind_label().to_string(),
            design_path: key.design_path().map(str::to_string),
            active_id: active_id.map(str::to_string),
            updated_at,
        };
        let bytes = serde_json::to_vec_pretty(&context).map_err(|e| format!("encode context.json: {e}"))?;
        write_atomic(&key_dir.join("context.json"), &bytes, false).map_err(|e| format!("write context.json: {e}"))
    }
}

fn write_conversation_dir(dir: &Path, snapshot: &ConversationSnapshot, include_draft: bool) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create conversation folder: {e}"))?;
    let assets_dir = dir.join("assets");
    let mut lines = Vec::new();
    for (idx, item) in snapshot.items.iter().enumerate() {
        let stored_item = item_to_stored(item, &assets_dir)?;
        let stamp = snapshot.times.get(idx).filter(|s| s.known()).map(|s| StoredStamp { at: s.at, took: s.took });
        let line = TranscriptLine { item: stored_item, stamp };
        let mut encoded = serde_json::to_vec(&line).map_err(|e| format!("encode transcript line: {e}"))?;
        encoded.push(b'\n');
        lines.extend_from_slice(&encoded);
    }
    write_atomic(&dir.join("transcript.jsonl"), &lines, false).map_err(|e| format!("write transcript.jsonl: {e}"))?;

    if let Some(entries) = snapshot.latest_plan() {
        let plan = PlanFile { version: STORE_VERSION, entries: entries.to_vec() };
        let bytes = serde_json::to_vec_pretty(&plan).map_err(|e| format!("encode plan.json: {e}"))?;
        write_atomic(&dir.join("plan.json"), &bytes, false).map_err(|e| format!("write plan.json: {e}"))?;
    } else {
        let plan_path = dir.join("plan.json");
        if plan_path.exists() {
            let _ = fs::remove_file(&plan_path);
        }
    }

    let draft_path = dir.join("draft.json");
    if include_draft && !snapshot.draft.is_empty() {
        let bytes = serde_json::to_vec_pretty(&snapshot.draft).map_err(|e| format!("encode draft.json: {e}"))?;
        write_atomic(&draft_path, &bytes, false).map_err(|e| format!("write draft.json: {e}"))?;
    } else if draft_path.exists() {
        let _ = fs::remove_file(&draft_path);
    }

    let meta = MetaFile {
        version: STORE_VERSION,
        id: snapshot.id.clone(),
        title: snapshot.title(),
        created_at: snapshot.created_at,
        updated_at: snapshot.updated_at,
        message_count: snapshot.message_count(),
        agent_id: snapshot.agent_id.clone(),
        model: snapshot.model.clone(),
        mode: snapshot.mode.clone(),
        config_choices: snapshot.config_choices.clone(),
        session_id: snapshot.session_id.clone(),
        session_cwd: snapshot.session_cwd.clone(),
        design_fingerprint: snapshot.design_fingerprint.clone(),
    };
    let meta_bytes = serde_json::to_vec_pretty(&meta).map_err(|e| format!("encode meta.json: {e}"))?;
    write_atomic(&dir.join("meta.json"), &meta_bytes, false).map_err(|e| format!("write meta.json: {e}"))?;
    Ok(())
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

    let draft = if include_draft {
        let draft_path = dir.join("draft.json");
        if draft_path.is_file() {
            read_bounded(&draft_path, MAX_META_BYTES)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<StoredDraft>(&bytes).ok())
                .unwrap_or_default()
        } else {
            StoredDraft::default()
        }
    } else {
        StoredDraft::default()
    };

    Ok(LoadedConversation {
        id: if is_safe_segment(&meta.id) { meta.id } else { new_conversation_id() },
        created_at: meta.created_at,
        agent_id: meta.agent_id,
        model: meta.model,
        mode: meta.mode,
        config_choices: meta.config_choices,
        session_id: meta.session_id,
        session_cwd: meta.session_cwd,
        design_fingerprint: meta.design_fingerprint,
        items,
        times,
        draft,
    })
}

fn item_to_stored(item: &Item, assets_dir: &Path) -> Result<StoredItem, String> {
    Ok(match item {
        Item::User { text, image, pictures, context, files, quotes } => {
            let mut stored_pics = Vec::with_capacity(pictures.len());
            for pic in pictures {
                if let Some(asset) = persist_asset(assets_dir, pic.bytes())? {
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

fn persist_asset(assets_dir: &Path, bytes: &[u8]) -> Result<Option<String>, String> {
    if bytes.is_empty() || bytes.len() > MAX_PICTURE_BYTES {
        return Ok(None);
    }
    fs::create_dir_all(assets_dir).map_err(|e| format!("create assets folder: {e}"))?;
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
        write_atomic(&target, bytes, false).map_err(|e| format!("write asset {name}: {e}"))?;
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

fn read_meta_id(dir: &Path) -> Option<String> {
    let bytes = read_bounded(&dir.join("meta.json"), MAX_META_BYTES).ok()?;
    let meta = serde_json::from_slice::<MetaFile>(&bytes).ok()?;
    is_safe_segment(&meta.id).then_some(meta.id)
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

fn merge_key_dir_move(src_dir: &Path, dst_dir: &Path) -> Result<(), String> {
    if !dst_dir.exists() {
        if let Some(parent) = dst_dir.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create parent folder: {e}"))?;
        }
        if fs::rename(src_dir, dst_dir).is_ok() {
            return Ok(());
        }
    }
    // Destination already exists or rename crossed filesystems: merge active & archives safely.
    let src_active = src_dir.join("active");
    if src_active.is_dir() {
        let dst_active = dst_dir.join("active");
        if dst_active.exists() {
            let _ = fs::remove_dir_all(&dst_active);
        }
        copy_dir_recursive(&src_active, &dst_active)?;
    }
    let src_archive = src_dir.join("archive");
    if src_archive.is_dir() {
        let dst_archive = dst_dir.join("archive");
        fs::create_dir_all(&dst_archive).map_err(|e| format!("create archive folder: {e}"))?;
        if let Ok(entries) = fs::read_dir(&src_archive) {
            for entry in entries.flatten() {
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
    }
    let _ = fs::remove_dir_all(src_dir);
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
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
            write_atomic(&dst_path, &bytes, false).map_err(|e| format!("copy {}: {e}", dst_path.display()))?;
        }
    }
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
            created_at: updated_at.saturating_sub(5000),
            updated_at,
            agent_id: Some("antigravity".into()),
            model: "gemini-4-neon".into(),
            mode: "edit".into(),
            config_choices,
            session_id: Some("sess-123".into()),
            session_cwd: Some("/work".into()),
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
                            group: 1,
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
        assert_eq!(loaded.draft.pending_texts, vec!["queued follow-up"]);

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

        let second = sample_snapshot("conv-b", "Newer chat", 2000);
        store.save_active(&key, &second).unwrap();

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
}
