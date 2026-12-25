//! Generation 3 Parameter Manager submodules: shared state, cached display model, responsive
//! width/dock budgeting with hysteresis and resizable splitters, unified intelligent search,
//! hierarchical tree-table presenter, responsive contextual inspector, global parameter tags UI,
//! and opt-in hierarchical import/export flow (#11978).

pub(super) mod actions;
pub(super) mod import_flow;
pub(super) mod inspector;
pub(super) mod layout;
pub(super) mod model;
pub(super) mod search_bar;
pub(super) mod tags_ui;
pub(super) mod tree_presenter;

use std::collections::{BTreeSet, HashMap};

pub(super) const DEFAULT_WIDTH: f32 = layout::DEFAULT_WIDTH;

pub(super) use model::{FilterChip, Scope, SearchFilter, SearchMode};

/// Shared Generation 3 UI state held inside [`super::ParamsDialog`].
pub(super) struct State {
    pub favorites: bool,
    pub scope: Scope,
    pub chip: FilterChip,
    /// Active unified search mode (`All` omni-search by default; restored to `All` on clear-all).
    pub search_mode: SearchMode,
    /// Active removable structured search filter chips (Group, Unit, Expr, Value, Comment, Deps, UsedBy).
    /// Tag chips live in `tag_filters` (preserving multi-tag AND/OR matching) and Type/Unused/Errors
    /// live in `chip` so all existing commands and tests remain synchronized.
    pub search_filters: Vec<SearchFilter>,
    /// Active global tag filters stored in canonical lowercase for case-insensitive matching.
    pub tag_filters: BTreeSet<String>,
    /// `true` = AND (parameter must carry every active tag); `false` = OR (any active tag).
    pub tag_match_all: bool,
    /// Explicitly selected parameter shown in the contextual inspector.
    pub inspected: Option<String>,
    /// Deferred inspector open from a `Name` cell click (`(name, clicked_at_seconds)`), preventing
    /// Right-inspector layout shift during egui's `max_double_click_delay` window.
    pub pending_inspect: Option<(String, f64)>,
    /// Whether the contextual inspector is allowed to display when a parameter is selected.
    pub inspector_enabled: bool,
    /// Whether initial persisted inspector preference / narrow-first-use default has been resolved.
    pub inspector_initialized: bool,
    /// Explicit reorder mode toggled from overflow `…` menu: reveals `⋮⋮` drag handles steadily.
    pub reorder_mode: bool,
    /// Newly created parameter queued to enter inline leaf-rename on the next frame.
    pub focus_created: Option<String>,
    /// Newly created parameter currently editing its leaf segment.
    pub naming_created: Option<String>,
    /// Parameter requested by dependency navigation (`Reads` / `Used by`) to scroll into view.
    pub scroll_to_param: Option<String>,
    /// Outer row rect recorded during grid rendering and forwarded to `ui_kit::Table::reveal_row`.
    pub pending_reveal_rect: Option<egui::Rect>,
    /// Pre-filter band expansion snapshot restored when all search filters clear.
    pub unfiltered: Option<HashMap<String, bool>>,
    /// Pre-filter vertical scroll offset restored when all search filters clear.
    pub pre_filter_scroll: Option<f32>,
    /// One-shot vertical scroll offset applied to the table scroll area after clearing search.
    pub restore_scroll_y: Option<f32>,
    /// Most recent vertical scroll offset observed on the parameter table.
    pub last_scroll_y: f32,
    /// Last resolved responsive layout tier (used for `±12 pt` hysteresis).
    pub tier: Option<layout::LayoutTier>,
    /// Current responsive inspector dock computed for the frame.
    pub dock: layout::InspectorDock,
    /// Whether the table viewport is wide enough to show the inline Comment column automatically.
    pub wide: bool,
    /// Whether the table viewport is too narrow to keep the `Used by` column inline.
    pub compact_table: bool,
    /// Active literal scrubber gesture: `(parameter_name, live_value, symmetric_bound)`.
    pub slider: Option<(String, f64, f64)>,
    /// Pending flat-dotted import awaiting explicit user opt-in via `ui_kit::Confirm`.
    pub pending_import: Option<import_flow::PendingImport>,
    /// Inline `+ Add tag…` input text inside the inspector.
    pub tag_input: String,
    /// Parameter name that owns `tag_input`, ensuring drafts never transfer across rows.
    pub tag_input_for: Option<String>,
    /// Parameter for which the unobtrusive `+ Add tag` disclosure in the inspector was explicitly opened.
    pub show_tag_editor_for: Option<String>,
    /// Request focus for `params:wb:tag_input` on the next frame after opening `+ Add tag`.
    pub focus_tag_input: bool,
    /// Whether the document-wide Tag Manager `ui_kit::Confirm` modal is open.
    pub manage_tags_open: bool,
    /// Active inline rename inside the Tag Manager: `(old_tag, draft_new_tag)`.
    pub manage_tags_rename: Option<(String, String)>,
    /// Draft tag text for bulk multi-selection tag add/remove.
    pub bulk_tag_input: String,
    /// Transient confirmation after clicking Copy Qualified Path: `(param_name, session_frame)`.
    pub copied_path: Option<(String, u64)>,
    /// Whether the collapsible `Properties` drawer at the bottom of the inspector is expanded.
    pub properties_open: bool,
    /// Explicit opt-in to display the inline Comment column even below `1,150 pt`.
    pub show_comments_col: bool,
    /// Set by `Ctrl+F` to focus the search box on the current frame.
    pub focus_search: bool,
    /// Set by "Restore default size" in overflow menu; consumed in `params_dialog::show`.
    pub restore_default_size: bool,
    /// Cached pre-lowered row index, counts, and autocomplete catalogs keyed by doc revision & filters.
    pub index: model::DisplayIndex,
}

impl Default for State {
    fn default() -> Self {
        Self {
            favorites: false,
            scope: Scope::All,
            chip: FilterChip::All,
            search_mode: SearchMode::All,
            search_filters: Vec::new(),
            tag_filters: BTreeSet::new(),
            tag_match_all: true,
            inspected: None,
            pending_inspect: None,
            inspector_enabled: true,
            inspector_initialized: false,
            reorder_mode: false,
            focus_created: None,
            naming_created: None,
            scroll_to_param: None,
            pending_reveal_rect: None,
            unfiltered: None,
            pre_filter_scroll: None,
            restore_scroll_y: None,
            last_scroll_y: 0.0,
            tier: None,
            dock: layout::InspectorDock::Hidden,
            wide: false,
            compact_table: false,
            slider: None,
            pending_import: None,
            tag_input: String::new(),
            tag_input_for: None,
            show_tag_editor_for: None,
            focus_tag_input: false,
            manage_tags_open: false,
            manage_tags_rename: None,
            bulk_tag_input: String::new(),
            copied_path: None,
            properties_open: false,
            show_comments_col: false,
            focus_search: false,
            restore_default_size: false,
            index: model::DisplayIndex::default(),
        }
    }
}

impl State {
    /// The first inline edit after Quick Add edits only the leaf segment so the user does not
    /// have to retype `servo.mounting.`. Later renames edit the full canonical path directly.
    pub fn initial_name(&self, name: &str, text: &str) -> String {
        if self.naming_created.as_deref() == Some(name)
            && !text.contains('.')
            && !text.trim().is_empty()
            && let Some((path, _)) = name.rsplit_once('.')
        {
            return format!("{path}.{}", text.trim());
        }
        text.to_owned()
    }

    pub fn reset_document(&mut self) {
        let inspector_enabled = self.inspector_enabled;
        let inspector_initialized = self.inspector_initialized;
        let tier = self.tier;
        *self = Self { inspector_enabled, inspector_initialized, tier, ..Self::default() };
    }

    pub fn filtered(&self, query: &str) -> bool {
        !query.trim().is_empty()
            || self.chip != FilterChip::All
            || !self.tag_filters.is_empty()
            || !self.search_filters.is_empty()
            || matches!(self.search_mode, SearchMode::Unused | SearchMode::Errors)
    }

    /// Clear every active search filter, tag filter, chip, and reset mode back to `All`.
    pub fn clear_filters(&mut self, query: &mut String) {
        query.clear();
        self.search_mode = SearchMode::All;
        self.search_filters.clear();
        self.chip = FilterChip::All;
        self.tag_filters.clear();
    }

    /// Clear any in-progress inspector tag draft and disclosure state.
    pub fn clear_tag_draft(&mut self) {
        self.tag_input.clear();
        self.tag_input_for = None;
        self.show_tag_editor_for = None;
        self.focus_tag_input = false;
    }

    /// Enforce that `tag_input` belongs exclusively to `param`, discarding any stale draft from
    /// another parameter (or from before the inspector closed).
    pub fn sync_tag_draft(&mut self, param: &str) {
        if self.tag_input_for.as_deref() != Some(param) {
            self.tag_input.clear();
            self.tag_input_for = Some(param.to_owned());
        }
    }

    pub fn has_modal(&self) -> bool {
        self.pending_import.is_some() || self.manage_tags_open
    }
}
