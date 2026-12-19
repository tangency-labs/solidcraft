//! Generation 3 Parameter Manager submodules: shared state, cached display model, responsive
//! width/dock budgeting, unified hierarchical tree-table presenter, responsive contextual
//! inspector, global parameter tags UI, and opt-in hierarchical import/export flow (#11978).

pub(super) mod actions;
pub(super) mod import_flow;
pub(super) mod inspector;
pub(super) mod layout;
pub(super) mod model;
pub(super) mod tags_ui;
pub(super) mod tree_presenter;

use std::collections::{BTreeSet, HashMap};

pub(super) const KIND: usize = 9;
pub(super) const DEFAULT_WIDTH: f32 = layout::DEFAULT_WIDTH;

pub(super) use model::{FilterChip, Scope};

/// Shared Generation 3 UI state held inside [`super::ParamsDialog`].
pub(super) struct State {
    pub favorites: bool,
    pub scope: Scope,
    pub chip: FilterChip,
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
    /// Newly created parameter queued to enter inline leaf-rename on the next frame.
    pub focus_created: Option<String>,
    /// Newly created parameter currently editing its leaf segment.
    pub naming_created: Option<String>,
    /// Parameter requested by dependency navigation (`Reads` / `Used by`) to scroll into view.
    pub scroll_to_param: Option<String>,
    /// Outer row rect recorded during grid rendering and forwarded to `ui_kit::Table::reveal_row`.
    pub pending_reveal_rect: Option<egui::Rect>,
    /// Pre-filter band expansion snapshot restored when search, type chip, and tag filters clear.
    pub unfiltered: Option<HashMap<String, bool>>,
    /// Current responsive inspector dock computed for the frame.
    pub dock: layout::InspectorDock,
    /// Whether the table viewport is wide enough to show the inline Comment column simultaneously.
    pub wide: bool,
    /// Active literal scrubber gesture: `(parameter_name, live_value, symmetric_bound)`.
    pub slider: Option<(String, f64, f64)>,
    /// Pending flat-dotted import awaiting explicit user opt-in via `ui_kit::Confirm`.
    pub pending_import: Option<import_flow::PendingImport>,
    /// Inline `+ Add tag…` input text inside the inspector.
    pub tag_input: String,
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
    /// Cached pre-lowered row index, counts, and tag catalog keyed by document revision & filters.
    pub index: model::DisplayIndex,
}

impl Default for State {
    fn default() -> Self {
        Self {
            favorites: false,
            scope: Scope::All,
            chip: FilterChip::All,
            tag_filters: BTreeSet::new(),
            tag_match_all: true,
            inspected: None,
            pending_inspect: None,
            inspector_enabled: true,
            focus_created: None,
            naming_created: None,
            scroll_to_param: None,
            pending_reveal_rect: None,
            unfiltered: None,
            dock: layout::InspectorDock::Hidden,
            wide: false,
            slider: None,
            pending_import: None,
            tag_input: String::new(),
            manage_tags_open: false,
            manage_tags_rename: None,
            bulk_tag_input: String::new(),
            copied_path: None,
            properties_open: false,
            show_comments_col: false,
            focus_search: false,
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
        *self = Self { inspector_enabled, ..Self::default() };
    }

    pub fn filtered(&self, query: &str) -> bool {
        !query.trim().is_empty() || self.chip != FilterChip::All || !self.tag_filters.is_empty()
    }

    pub fn has_modal(&self) -> bool {
        self.pending_import.is_some() || self.manage_tags_open
    }
}
