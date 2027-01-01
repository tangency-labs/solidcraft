//! Several open designs, as tabs in the application bar. The active design lives in the app as
//! always (`app.session`, `app.cam`…); the others wait here with their own session (undo,
//! selection), camera, agent conversation and per-design view state, and are swapped in when
//! their tab is picked.
//! Closing a design with unsaved changes asks first, and so does quitting: one "save changes?"
//! for the unsaved designs in this window ([`request_quit`]).

use crate::i18n::LocaleNames as _;
use egui::Rect;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_viewport::Camera;

use crate::SolveApp;
use crate::design_tab_prefs::DesignTabPrefs;
use crate::ui_kit;
use solidcraft_views::{DesignView, ViewKind, ViewSet};

/// Continue transient shot queues without adopting their document or view into the active tab.
pub(crate) fn advance_render_batches(app: &mut SolveApp, ctx: &egui::Context) {
    let mut error = None;
    for slot in app.docs.slots.iter_mut().flatten() {
        if let Err(failure) = slot.session.advance_render_batch() {
            error = Some(failure.to_string());
        }
        let queue = slot.session.render_queue_state();
        if queue.running != 0 || queue.waiting != 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    if let Some(error) = error {
        app.set_status(error, true);
    }
}

/// Most designs open at once.
pub const MAX_OPEN: usize = 32;

/// A design that is not the active one: everything that belongs to it alone.
pub struct DocSlot {
    pub(crate) session: Session,
    pub(crate) autosave: Option<solidcraft_engine::recovery::Autosaver>,
    pub(crate) big_operation: bool,
    pub(crate) cam: Camera,
    forms: Option<Box<crate::forms_prototype::State>>,
    pub(crate) pending_feature_edit: Option<crate::feature_edit::PendingFeatureEdit>,
    pre_sketch_cam: Option<crate::PreSketchView>,
    /// The view its open Extrude turns back to when it closes (#9176).
    pre_extrude_cam: Option<Camera>,
    pub(crate) sketch_last_views: crate::SketchLastViews,
    pre_sketch_component: Option<crate::PreSketchComponent>,
    pre_edit_component: Option<crate::PreEditComponent>,
    view: DocView,
    reveals: crate::browser::PendingReveals,
    /// What is picked in its browser, kept while another design is shown (#6990).
    picks: crate::browser::BrowserPicks,
    /// The offer to stand up a file just brought into it, kept while another design is shown (#6990).
    pub(crate) stand_up: crate::stand_up::Parked,
    pub(crate) agent_chat: crate::agent_chat::AgentChat,
    /// Its linked design files as the design last read them (`Documents::link_stamps`).
    link_stamps: Vec<(u64, crate::linked_source::Stamp)>,
    /// The folders the caller that opened it may use (`Documents::link_scope`).
    link_scope: Option<solidcraft_engine::io::vfs::PathScope>,
    edit_in_place: Option<crate::edit_in_place::PartContext>,
    /// The dialog or tool it had open and its toolbar tab, kept while another design is shown.
    work: DocWork,
    /// What it has computing off the window thread or waiting its turn.
    pub(crate) jobs: crate::deferred::DocJobs,
    /// Built on the kernel the program used before it switched (Preferences' Kernel): built from
    /// nothing, off the window thread, when it is next shown ([`crate::prefs::rebuild_open_designs`]).
    pub(crate) kernel_rebuild_owed: bool,
    /// Which tab it is ([`next_tab`]): the same for as long as the tab is open.
    pub(crate) tab: u64,
    /// The views of the design (its sub-tabs), kept while another design is shown.
    views: ViewSet,
    /// What each of its views shows besides the camera ([`ViewInspect`]), kept while another design is shown.
    inspect: ViewInspect,
    navigation: ViewNavigation,
    /// Opened behind the shown design: framed when it is first shown.
    fit: bool,
    /// Restored behind the shown design: apply the remembered workspace and camera once.
    restore_views: bool,
}

impl DocSlot {
    /// Drop cached Form state so the next switch reloads it from the session.
    pub(crate) fn clear_forms(&mut self) {
        self.forms = None;
    }
}

/// What a design was doing when its tab was left, with the "Keep dialogs and tools open when
/// switching designs" preference (`keep_work_on_tab_switch`, #9360): the open dialog with its
/// picks and values, the Parameters and Design Properties windows with what was typed in them
/// (#26352), the tool, and the toolbar tab. They act on that design's session, which waits in
/// the same slot, so showing the tab again picks up exactly where it was left.
#[derive(Default)]
struct DocWork {
    /// Shared panel content belongs to the design, independently of its current placement.
    bom: Option<crate::bom_panel::BomPanel>,
    params: Option<crate::params_dialog::ParamsDialog>,
    design_properties: Option<crate::design_properties::DesignProperties>,
    dialog: Option<crate::dialogs::Dialog>,
    /// An idle cable draft follows the same keep-work preference as a feature dialog.
    cable_route: Option<crate::cable_route::CableDraft>,
    /// A New Sketch of that dialog (#6383): its checkpoint is in this design's session.
    inline_sketch: Option<crate::command_sketch::InlineSketch>,
    editing_state: Option<crate::dialogs::EditingState>,
    tool: Option<crate::tools::Tool>,
    /// The toolbar tab shown, its contextual tab and the tab a sketch returns to (`None`: the
    /// design was left with both preferences off, or is new, and comes back on MODEL).
    tab: Option<(String, Option<String>, Option<String>)>,
}

impl DocWork {
    fn is_working(&self) -> bool {
        self.dialog.is_some() || self.editing_state.is_some() || self.tool.is_some() || self.cable_route.is_some()
    }
}

/// Only Apply is a confirmed change not yet in the session. A draft still needs its
/// original revision, though: Save As can rename the design and invalidate it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CableWork {
    None,
    Draft,
    Applying,
}

impl CableWork {
    fn of(draft: Option<&crate::cable_route::CableDraft>) -> Self {
        match draft {
            None => Self::None,
            Some(d) if d.applying => Self::Applying,
            Some(_) => Self::Draft,
        }
    }
}

/// A detached view can temporarily present a different tab, parking even a pending Apply.
pub(crate) fn cable_work(app: &SolveApp, i: usize) -> CableWork {
    if i == app.docs.active { CableWork::of(app.cable_route.as_ref()) } else { app.docs.slot(i).map_or(CableWork::None, DocSlot::cable_work) }
}

pub(crate) fn cable_applying(app: &SolveApp, i: usize) -> bool {
    cable_work(app, i) == CableWork::Applying
}

/// A client switching the visible tab would cancel an Apply even if it kept the design open.
pub(crate) fn check_cable_switch(app: &SolveApp) -> Result<(), String> {
    if cable_applying(app, app.docs.active) {
        return Err(tr!(app, "ui.cable.finish_first").to_owned());
    }
    Ok(())
}

pub(crate) fn finish_cable_first(app: &mut SolveApp) {
    app.set_localized_status(tr!(app, "ui.cable.finish_first").to_owned(), true);
}

/// Home hides the panel that takes up a confirmed cable change, cancelling it.
pub(crate) fn open_home(app: &mut SolveApp) {
    if cable_applying(app, app.docs.active) {
        return finish_cable_first(app);
    }
    app.home.show(app.session.revision);
}

impl DocSlot {
    pub(crate) fn cable_work(&self) -> CableWork {
        CableWork::of(self.work.cable_route.as_ref())
    }

    pub(crate) fn edit_in_place_assembly(&self) -> Option<&str> {
        self.edit_in_place.as_ref().map(|c| c.assembly.as_str())
    }

    pub(crate) fn is_busy_for_edit_in_place(&self) -> bool {
        self.session.active_sketch.is_some() || self.pending_feature_edit.is_some() || self.work.is_working() || self.jobs.chat_jobs.is_busy()
    }

    pub(crate) fn is_idle_for_background_release(&self) -> bool {
        self.session.active_sketch.is_none()
            && self.pending_feature_edit.is_none()
            && !self.work.is_working()
            && self.jobs.is_idle()
            && !self.agent_chat.has_active_turn()
    }

    /// Release cached kernel forms held by this background slot when it has no active sketch,
    /// pending edit, open dialog/tool, background job, or Assistant turn targeting it.
    pub(crate) fn release_background_forms_if_idle(&mut self, busy_elsewhere: bool) {
        if !busy_elsewhere && self.is_idle_for_background_release() {
            free_forms_off_window(self.session.release_background_forms());
        }
    }
}

/// Free a left design's kernel forms on a thread of their own: those of a large import take half
/// a second to free. The thread rests for as long as it frees, so that the window, which shares
/// the memory allocator with it, is not held up when the design is gone back to at once. Where no
/// thread starts (the browser has none) they are freed here, at once.
fn free_forms_off_window(forms: Vec<solidcraft_kernel::LetGoForm>) {
    if forms.is_empty() {
        return;
    }
    let _ = solidcraft_kernel::kernel_thread("left design").spawn(move || {
        let mut began = web_time::Instant::now();
        for form in forms {
            drop(form);
            let freeing = began.elapsed();
            if freeing >= std::time::Duration::from_millis(1) {
                std::thread::sleep(freeing);
                began = web_time::Instant::now();
            }
        }
    });
}

/// Take the active design's dialog, Parameters and Design Properties windows, tool and toolbar
/// tab, to keep with its tab. A feature still computing after OK can't wait (its result belongs
/// to the window thread): that dialog is cancelled, as without the preference. Without the
/// preference the toolbar tab is still kept (`remember_toolbar_tab`), once the dialog and tool
/// are gone, so it is a tab they leave behind.
fn take_work(app: &mut SolveApp, presenting: bool) -> DocWork {
    // Points of a 3D curve half drawn stay in the design they were clicked in.
    crate::sketch3d::clear_chain();
    let bom = app.bom.take();
    // Parameters and Design Properties hold no part of a feature still computing, so they follow
    // the preference alone. Without it they close as their close buttons close them: what was
    // typed and not applied goes.
    let keep_windows = presenting || app.preferences.keep_work_on_tab_switch;
    let params = app.params.take().filter(|_| keep_windows);
    let design_properties = app.design_properties.take().filter(|_| keep_windows);
    if !presenting && (!app.preferences.keep_work_on_tab_switch || app.applying.is_some()) {
        crate::dialogs::cancel(app);
        // A sketch still open for a New Sketch stays, as any open sketch does.
        crate::command_sketch::forget(app);
        app.tool = None;
        crate::drawing_workspace::close_panel(app);
        let tab = app.preferences.remember_toolbar_tab.then(|| (app.ui.tab.clone(), app.ui.ribbon_context.clone(), app.ui.mode_return_tab.clone()));
        return DocWork { bom, params, design_properties, tab, ..DocWork::default() };
    }
    DocWork {
        bom,
        params,
        design_properties,
        dialog: app.dialog.take(),
        cable_route: app.cable_route.take(),
        inline_sketch: app.inline_sketch.take(),
        editing_state: app.editing_state.take(),
        tool: app.tool.take(),
        tab: Some((app.ui.tab.clone(), app.ui.ribbon_context.clone(), app.ui.mode_return_tab.clone())),
    }
}

/// Give the incoming design back what [`take_work`] kept of it, after its session is in the app.
/// Kept work comes back even when the preference was turned off since: the dialog may hold the
/// design's history rolled back for an edit, and only the dialog's Cancel or OK puts it back.
fn put_work(app: &mut SolveApp, work: DocWork) {
    app.bom = work.bom;
    app.params = work.params;
    app.design_properties = work.design_properties;
    crate::bom_panel::set_focus_pending(app, true);
    // Session::invalidate_view accounts for the tab's view-only revision jump.
    // Keep the editor's original source counters paired: restore_editor accepts
    // that view delta while still refusing any changed authoring context.
    app.dialog = work.dialog;
    app.cable_route = work.cable_route;
    app.inline_sketch = work.inline_sketch;
    app.editing_state = work.editing_state;
    app.tool = work.tool;
    match work.tab {
        Some((tab, context, back)) => {
            app.ui.tab = tab;
            app.ui.ribbon_context = context;
            app.ui.mode_return_tab = back;
        }
        None => {
            app.ui.ribbon_context = None;
            // A design that comes back on a sheet is in its drawing, not in the model (#44004).
            let drawing = app.preferences.workspace_follows_view && crate::workspace::sheet_scope(app);
            app.ui.tab = if drawing { "DRAWING LAYOUT" } else { "MODEL" }.into();
        }
    }
    crate::workspace::sync_context(app);
    crate::drawing_workspace::swap_selection(app);
    crate::workspace::sync_history(app);
}

/// The per-design part of the UI state the session doesn't keep (what is hidden, shown or locked
/// is in the session's `visibility`, saved with the design).
#[derive(Default)]
struct DocView {
    render: crate::render_workspace::ViewState,
    /// The runs and folders opened and folded in its History, and which part of the design it
    /// shows.
    history_folds: crate::history_folds::Folds,
    timeline_scope: crate::timeline_scope::Scope,
    timeline_followed: Option<Option<u64>>,
    /// Bodies, components and features copied or cut in this design: their names and paths mean nothing
    /// in another one (copied features stay with the session the same way). Another design
    /// pastes them from `SolveApp::foreign_copy`.
    copied_bodies: Vec<String>,
    copied_placements: Vec<Vec<u64>>,
    cut: crate::edit_clipboard::CutSet,
    /// `SolveApp::own_clipboard_stamp`.
    own_clipboard_stamp: u64,
    /// Its Drawing workspace: the sheet page (sheet, zoom, camera) and the panels open on it.
    drawing: crate::drawing_workspace::State,
}

impl DocSlot {
    fn new(session: Session) -> DocSlot {
        let cam = Camera { frame: session.doc.view_frame, ..Camera::default() };
        DocSlot {
            session,
            autosave: None,
            big_operation: false,
            cam,
            forms: None,
            pending_feature_edit: None,
            pre_sketch_cam: None,
            pre_extrude_cam: None,
            sketch_last_views: Default::default(),
            pre_sketch_component: None,
            pre_edit_component: None,
            view: DocView::default(),
            reveals: Default::default(),
            picks: Default::default(),
            stand_up: Default::default(),
            agent_chat: Default::default(),
            link_stamps: Vec::new(),
            link_scope: None,
            edit_in_place: None,
            work: DocWork::default(),
            jobs: Default::default(),
            kernel_rebuild_owed: false,
            tab: next_tab(),
            views: ViewSet::new(),
            inspect: ViewInspect::new(),
            navigation: ViewNavigation::new(),
            fit: false,
            restore_views: false,
        }
    }
}

/// A new tab's number ([`DocSlot::tab`], [`Documents::active_tab`]).
pub(crate) fn next_tab() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// What a place of a layout shows when the design has no view for it yet (the Layout menu's
/// "Empty cells show"). A choice for this session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutFill {
    /// A new angle of the shown view: a copy of it.
    #[default]
    Angle,
    /// The standard views in turn: front, right, top.
    Standard,
    /// An empty cell that asks what to show.
    Picker,
}

impl LayoutFill {
    pub const ALL: [LayoutFill; 3] = [LayoutFill::Angle, LayoutFill::Standard, LayoutFill::Picker];

    /// The key the Layout menu's row has.
    pub fn key(self) -> &'static str {
        match self {
            LayoutFill::Angle => "fill.angle",
            LayoutFill::Standard => "fill.standard",
            LayoutFill::Picker => "fill.picker",
        }
    }
}

/// The open designs: one slot per tab; the active tab's slot is empty (its design is in the app).
#[derive(Default)]
pub struct Documents {
    /// What the places of a layout without a view show ([`LayoutFill`]).
    pub(crate) layout_fill: LayoutFill,
    /// A temporary picture, never part of a design's saved layout.
    pub(crate) selection_preview: Option<Box<crate::view_tiles::SelectionPreview>>,
    slots: Vec<Option<DocSlot>>,
    pub active: usize,
    /// A tab waiting for the answer to "save changes?".
    pub closing: Option<usize>,
    /// A tab waiting for confirmation to stop an active assistant task before closing.
    pub(crate) closing_busy: Option<usize>,
    /// Tab ID already confirmed for closing while its assistant was busy, so a dirty tab
    /// transitions to the save prompt without re-prompting.
    busy_close_confirmed: Option<u64>,
    /// File > Revert to Saved is asking whether to drop the active design's unsaved changes.
    pub reverting: bool,
    /// The tab [`Self::reverting`] asks about.
    reverting_tab: u64,
    /// Quitting: the tabs answered so far with Don't Save (`None`: not quitting).
    pub quitting: Option<Vec<usize>>,
    /// The person (or `app.quit`) chose to quit. A close the host forces (a system shutdown, a
    /// lost GPU) sets only `SolveApp::quit_requested`.
    pub(crate) quit_chosen: bool,
    /// The "save changes?" button the arrow keys have picked; Enter gives it.
    pub choice: Answer,
    /// A grouped prompt and its save queue; row actions update the remaining tab indices.
    group: Option<SaveGroup>,
    /// Save As is answering a Close/Quit prompt.
    saving: bool,
    /// Close Other Tabs / Close All Tabs: the tabs still to close, in increasing order (the last
    /// is closed first, so the ones before it keep their places). One with unsaved changes asks
    /// first; Cancel stops the rest (#3055).
    pub batch: Option<Vec<usize>>,
    /// The shown design's linked design files as it last read them: their modification time and
    /// size when Update Links last read each without an error, or when the design first showed
    /// the link (opened, adopted in place, the link just made).
    /// Coming back to its tab reads again those that differ (`linked_source::update_changed`).
    pub(crate) link_stamps: Vec<(u64, crate::linked_source::Stamp)>,
    /// The design being shown was opened through the control channel or by the assistant: it
    /// never asks whether to load linked files from other folders (`link_folders_prompt`).
    pub(crate) quiet_open: bool,
    /// While adopting a design whose dependency check warned, keep its saved linked bodies.
    pub(crate) keep_saved_links_on_open: bool,
    /// The folders the caller that opened the shown design may use, when a model that reaches
    /// files only through the app opened it (`file_load::Request::link_scope`): the links it reads
    /// by itself are read within them too. `None` for a design the user, an MCP client or an
    /// agent program opened: those already have the machine.
    pub(crate) link_scope: Option<solidcraft_engine::io::vfs::PathScope>,
    /// The scope of the open being adopted ([`adopt`]), handed to the design it shows.
    pub(crate) opening_scope: Option<solidcraft_engine::io::vfs::PathScope>,
    /// The control request being handled comes from a model that reaches files only through the
    /// app (`ControlRequest::app_only`): a design it puts in the tab keeps its folders.
    pub(crate) app_only_caller: bool,
    /// The shown tab's number ([`DocSlot::tab`]); 0 until it is first asked for ([`active_tab`]).
    active_tab: u64,
    /// The shown design's views ([`DocSlot::views`] for the others); see [`apply_view`].
    pub(crate) views: ViewSet,
    /// What each of the shown design's views shows besides the camera ([`DocSlot::inspect`] for the others).
    pub(crate) inspect: ViewInspect,
    navigation: ViewNavigation,
    /// Recalled framing waits for selection, across passive native-window swaps.
    restore_views: bool,
    /// Where the designs' views are remembered for "Reopen a design's views next time it opens".
    pub(crate) view_memory: crate::view_memory::Store,
    /// A remembered Model camera was shown ([`apply_recalled_view`]): a program's command that
    /// opened the design leaves it as it is (`control::execute`).
    pub(crate) camera_recalled: bool,
    /// A view's name being typed in its sub-tab ([`view_rename_start`]).
    pub(crate) view_rename: Option<ViewRename>,
    /// Click placement in progress (design tab id, view id).
    pub(crate) view_placement: Option<(u64, u64)>,
    /// The active tab's own parked conversation while `agent_shared_session` is enabled, so
    /// switching tabs never hands one tab's parked chat to another tab's slot. Boxed so
    /// `Documents` / `SolveApp` does not double its inline stack footprint with a second `AgentChat`.
    parked_agent_chat: Option<Box<crate::agent_chat::AgentChat>>,
    /// The last design closed: its picture on the GPU is let go of at the end of the frame
    /// ([`SolveApp::retain_view_pictures`]).
    pub(crate) last_closed: bool,
    /// Recently active tab ids, oldest first and current last, so `document.close` returns to
    /// the previously active tab instead of jumping to a neighbour.
    recent_tabs: Vec<u64>,
}

/// A view of the shown design whose name is being typed: the view, the text and whether the
/// field has taken the focus.
pub(crate) struct ViewRename {
    view: u64,
    text: String,
    focused: bool,
    /// The design it was begun in (see [`give_up_renames_of_other_designs`]).
    session: u64,
}

/// Give up a rename begun in another design than the one shown (another tab, a design closed,
/// opened, started or imported): a refused name stays in its field only while its design is
/// shown, and the same id in another design names something else.
pub(crate) fn give_up_renames_of_other_designs(app: &mut SolveApp) {
    let shown = app.session.uid;
    if app.menu.rename.as_ref().is_some_and(|r| r.session != shown) {
        app.menu.rename = None;
    }
    if app.docs.view_rename.as_ref().is_some_and(|r| r.session != shown) {
        app.docs.view_rename = None;
    }
}

struct SaveGroup {
    rows: Vec<(usize, bool)>,
    /// Each row's preview picture once it is drawn (#28477), by tab: `None` for a design with
    /// nothing to draw. A row not listed here yet waits for its picture.
    previews: Vec<(usize, Option<crate::ui_kit::PreviewTextures>)>,
    pending: Vec<usize>,
    /// A row save restores the shown tab and prompt on cancellation or failure.
    saving_row: Option<(usize, usize)>,
}

/// Start one confirmation before any tab (including clean tabs) is removed.
fn start_group(app: &mut SolveApp, tabs: &[usize]) -> bool {
    if app.preferences.save_prompt_one_at_a_time {
        return false;
    }
    let rows: Vec<_> = tabs.iter().copied().filter(|i| *i < app.docs.count() && dirty(app, *i)).map(|i| (i, true)).collect();
    if rows.len() < 2 {
        return false;
    }
    app.docs.closing = rows.first().map(|(i, _)| *i);
    app.docs.choice = Answer::Save;
    app.docs.group = Some(SaveGroup { rows, previews: Vec::new(), pending: Vec::new(), saving_row: None });
    true
}

/// Finish only after all selected writes succeed. Unselected designs are discarded together.
fn finish_group(app: &mut SolveApp) {
    let Some(group) = app.docs.group.take() else { return };
    app.docs.closing = None;
    app.docs.busy_close_confirmed = None;
    if let Some(skip) = app.docs.quitting.as_mut() {
        skip.extend(group.rows.into_iter().map(|(i, _)| i));
        quit_step(app);
    } else if let Some(tabs) = app.docs.batch.clone() {
        for i in tabs.into_iter().rev() {
            close(app, i, true);
        }
        app.docs.batch = None;
        crate::linked_source::update_changed(app);
    }
}

fn save_group_next(app: &mut SolveApp) {
    let next = app.docs.group.as_mut().and_then(|g| g.pending.pop());
    let Some(i) = next else {
        group_saved(app);
        return;
    };
    save_to_close(app, i);
}

/// A close prompt for another design may switch tabs to save it. Don't let that
/// switch silently cancel an Apply on the tab we are leaving.
fn save_to_close(app: &mut SolveApp, i: usize) {
    if cable_applying(app, app.docs.active) || cable_applying(app, i) {
        return cancel_close_for_cable(app);
    }
    switch(app, i);
    app.docs.closing = Some(i);
    app.docs.saving = true;
    crate::toolbar::save(app);
    if !app.file_picker_busy() {
        saved_for_close(app);
    }
}

/// Every ticked design was saved, or none is to be. That can take minutes (a weld being built): one that has changes
/// again, or for the first time, is asked about before any tab goes. Only an unticked one is discarded.
fn group_saved(app: &mut SolveApp) {
    let scope = if app.docs.quitting.is_some() { (0..app.docs.count()).collect() } else { app.docs.batch.clone().unwrap_or_default() };
    let rows = app.docs.group.as_ref().map(|g| g.rows.clone()).unwrap_or_default();
    let discarded = |i: usize| rows.iter().any(|(row, ticked)| *row == i && !ticked);
    let left: Vec<usize> = scope.into_iter().filter(|i| dirty(app, *i) && !discarded(*i)).collect();
    let Some(first) = left.first().copied() else {
        finish_group(app);
        return;
    };
    if let Some(group) = app.docs.group.as_mut() {
        group.rows.extend(left.into_iter().filter(|i| !rows.iter().any(|(row, _)| row == i)).map(|i| (i, true)));
        group.rows.sort_unstable();
    }
    app.docs.closing = Some(first);
}

/// Answer one grouped row through the same save flow as Save Selected.
fn answer_row(app: &mut SolveApp, i: usize, save: bool) {
    if app.file_picker_busy() || app.docs.saving || !app.docs.group.as_ref().is_some_and(|g| g.rows.iter().any(|(row, _)| *row == i)) {
        return;
    }
    if !save {
        close_group_row(app, i);
        return;
    }
    if i == app.docs.active && crate::weld_wait::delete_asked(app) {
        answer_prompt(app, Answer::Cancel);
        return;
    }
    let previous = (app.docs.active, app.docs.closing.unwrap_or(i));
    if let Some(group) = app.docs.group.as_mut() {
        group.saving_row = Some(previous);
    }
    save_to_close(app, i);
}

/// Remove an answered tab and adjust every remaining target after the tab strip shifts.
fn close_group_row(app: &mut SolveApp, i: usize) {
    // Before the rows shift: the tab stays if its promised copy cannot be written.
    let uid = open_sessions(app).get(i).map(|s| s.uid);
    if uid.is_some_and(|uid| !crate::recovery_ui::settle_kept_copy(app, uid)) {
        return;
    }
    let Some(mut group) = app.docs.group.take() else { return };
    let mut batch = app.docs.batch.clone();
    let mut quitting = app.docs.quitting.clone();
    close(app, i, true);
    group.rows.retain(|(row, _)| *row != i);
    for (row, _) in &mut group.rows {
        if *row > i {
            *row -= 1;
        }
    }
    group.previews.retain(|(row, _)| *row != i);
    for (row, _) in &mut group.previews {
        if *row > i {
            *row -= 1;
        }
    }
    for indices in [&mut batch, &mut quitting].into_iter().flatten() {
        indices.retain(|row| *row != i);
        for row in indices {
            if *row > i {
                *row -= 1;
            }
        }
    }
    app.docs.batch = batch;
    app.docs.quitting = quitting;
    app.docs.closing = group.rows.first().map(|(row, _)| *row);
    let done = group.rows.is_empty();
    app.docs.group = Some(group);
    if done {
        group_saved(app);
    }
}

impl Documents {
    fn note_recent_tab(&mut self, tab: u64) {
        if tab == 0 {
            return;
        }
        self.recent_tabs.retain(|&id| id != tab);
        self.recent_tabs.push(tab);
    }

    /// The tabs a question or a close under way is about, by their places.
    fn asked_places(&mut self) -> impl Iterator<Item = &mut usize> {
        let lists = self.quitting.iter_mut().chain(&mut self.batch).flatten();
        self.closing.iter_mut().chain(&mut self.closing_busy).chain(lists)
    }

    /// Put `slot` in at place `at`: the shown design, and the tabs a question is about, move along.
    fn insert_slot(&mut self, at: usize, slot: DocSlot) {
        self.slots.insert(at, Some(slot));
        if self.active >= at {
            self.active += 1;
        }
        self.asked_places().filter(|place| **place >= at).for_each(|place| *place += 1);
    }

    /// Whether a close, busy-assistant close, quit, batch-close, or grouped-save prompt is active.
    pub(crate) fn save_prompt_busy(&self) -> bool {
        self.closing.is_some() || self.closing_busy.is_some() || self.quitting.is_some() || self.batch.is_some() || self.group.is_some()
    }

    pub(crate) fn background_mut(&mut self) -> impl Iterator<Item = &mut DocSlot> {
        self.slots.iter_mut().filter_map(Option::as_mut)
    }

    pub(crate) fn background_slots(&self) -> impl Iterator<Item = &DocSlot> {
        self.slots.iter().filter_map(Option::as_ref)
    }

    /// The tab at `index` when it is not the shown one.
    pub(crate) fn slot(&self, index: usize) -> Option<&DocSlot> {
        self.slots.get(index).and_then(Option::as_ref)
    }

    /// [`Self::slot`], to change.
    pub(crate) fn slot_mut(&mut self, index: usize) -> Option<&mut DocSlot> {
        self.slots.get_mut(index).and_then(Option::as_mut)
    }

    /// The background slot (a tab not shown) holding the design with `uid`.
    pub(crate) fn background_slot_mut(&mut self, uid: u64) -> Option<&mut DocSlot> {
        self.slots.iter_mut().flatten().find(|slot| slot.session.uid == uid)
    }

    /// The background slot (a tab not shown) for stable tab id `tab`.
    pub(crate) fn slot_for_tab(&self, tab: u64) -> Option<&DocSlot> {
        (tab != 0).then(|| self.slots.iter().flatten().find(|slot| slot.tab == tab)).flatten()
    }

    /// [`Self::slot_for_tab`], to change.
    pub(crate) fn slot_for_tab_mut(&mut self, tab: u64) -> Option<&mut DocSlot> {
        (tab != 0).then(|| self.slots.iter_mut().flatten().find(|slot| slot.tab == tab)).flatten()
    }

    /// Tab strip index of `tab`, whether shown or in the background.
    pub(crate) fn tab_index(&self, tab: u64) -> Option<usize> {
        if tab == 0 {
            return None;
        }
        if self.active_tab == tab { Some(self.active) } else { self.slots.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.tab == tab)) }
    }

    /// The designs in the tabs not shown.
    pub(crate) fn background(&self) -> impl Iterator<Item = &Session> {
        self.slots.iter().filter_map(Option::as_ref).map(|slot| &slot.session)
    }

    fn is_other_slot_busy_on_tab(&self, tab: u64) -> bool {
        self.slots.iter().enumerate().any(|(idx, slot)| idx != self.active && slot.as_ref().is_some_and(|s| s.agent_chat.is_busy_on_tab(tab)))
    }

    /// The shown tab's number: a file operation for its design waits for it to be shown again.
    pub(crate) fn active_tab(&mut self) -> u64 {
        if self.active_tab == 0 {
            self.active_tab = next_tab();
        }
        self.active_tab
    }

    /// [`Self::active_tab`], without numbering a tab not asked for yet (0).
    pub(crate) fn current_tab(&self) -> u64 {
        self.active_tab
    }

    /// Whether the tab numbered `tab` is still open: the one shown, or one behind it. A file
    /// operation bound to a tab that is gone has nothing left to land in.
    pub(crate) fn tab_open(&self, tab: u64) -> bool {
        self.active_tab == tab || self.slots.iter().flatten().any(|slot| slot.tab == tab)
    }

    /// The place among the tabs of the tab numbered `tab` behind the one shown, while it holds a
    /// [`Session::provisional`] design.
    pub(crate) fn provisional_behind(&self, tab: u64) -> Option<usize> {
        self.slots.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.tab == tab && slot.session.provisional))
    }

    /// Number of open designs (at least the active one).
    pub fn count(&self) -> usize {
        self.slots.len().max(1)
    }
}

/// Route native render completion by the document-lifetime owner, never by the
/// selected tab or a mutable path/name. The engine capsule verifies its registry.
pub(crate) fn render_owner(app: &SolveApp, uid: u64) -> Option<&Session> {
    if app.session.uid == uid { Some(&app.session) } else { app.docs.background().find(|s| s.uid == uid) }
}
pub(crate) fn with_render_owner<T>(
    app: &mut SolveApp,
    uid: u64,
    apply: impl FnOnce(&mut Session, &mut crate::render_workspace::ViewState) -> T,
) -> Option<T> {
    if app.session.uid == uid {
        Some(apply(&mut app.session, &mut app.render_workspace.view))
    } else {
        let slot = app.docs.background_mut().find(|slot| slot.session.uid == uid)?;
        Some(apply(&mut slot.session, &mut slot.view.render))
    }
}

/// The Render view state of every open design, the shown one's first.
pub(crate) fn render_views(app: &mut SolveApp) -> impl Iterator<Item = &mut crate::render_workspace::ViewState> {
    std::iter::once(&mut app.render_workspace.view).chain(app.docs.background_mut().map(|slot| &mut slot.view.render))
}

/// The host renamed a design file: every open tab of that path follows it, including the
/// borrowed design name the tab title shows (#11375).
pub fn follow_file_rename(app: &mut SolveApp, old_path: &str, new_path: &str) {
    app.session.follow_file_rename(old_path, new_path);
    for slot in app.docs.background_mut() {
        slot.session.follow_file_rename(old_path, new_path);
    }
}

fn take_view(app: &mut SolveApp) -> DocView {
    DocView {
        render: std::mem::take(&mut app.render_workspace.view),
        history_folds: std::mem::take(&mut app.tree.history_folds),
        timeline_scope: std::mem::take(&mut app.tree.timeline_scope),
        timeline_followed: app.tree.timeline_followed.take(),
        copied_bodies: std::mem::take(&mut app.copied_bodies),
        copied_placements: std::mem::take(&mut app.copied_placements),
        cut: std::mem::take(&mut app.cut),
        own_clipboard_stamp: app.own_clipboard_stamp,
        drawing: std::mem::take(&mut app.drawing_workspace),
    }
}

fn put_view(app: &mut SolveApp, v: DocView) {
    app.render_workspace.view = v.render;
    crate::render_workspace::invalidate_images(app);
    crate::render_workspace::invalidate_scene(app);
    crate::render_workspace::sync_backend(app);
    app.tree.history_folds = v.history_folds;
    app.tree.timeline_scope = v.timeline_scope;
    app.tree.timeline_followed = v.timeline_followed;
    app.copied_bodies = v.copied_bodies;
    app.copied_placements = v.copied_placements;
    app.cut = v.cut;
    app.own_clipboard_stamp = v.own_clipboard_stamp;
    app.drawing_workspace = v.drawing;
    crate::edit_clipboard::drop_stale(app);
}

/// The design shown was closed: what the window kept to draw it goes, so that it is freed. A design
/// only left for another tab keeps it: what the other one does not replace serves again on the way back.
pub(crate) fn forget_closed(app: &mut SolveApp) {
    app.preview.reset();
    app.viewport.forget_design();
    crate::point_clouds::forget();
    crate::model_weld_symbols::forget_ties();
}

/// Shows design `slot`, giving back the one shown until now. One built on the kernel the program
/// used before it switched is built again on this one, off the window thread
/// ([`DocSlot::kernel_rebuild_owed`]).
fn swap_in(app: &mut SolveApp, slot: DocSlot, presenting: bool) -> DocSlot {
    let owed = slot.kernel_rebuild_owed;
    let out = swap_in_shown(app, slot, presenting);
    if owed {
        crate::prefs::rebuild_open_designs_shown(app);
    }
    out
}

fn swap_in_shown(app: &mut SolveApp, mut slot: DocSlot, presenting: bool) -> DocSlot {
    keep_look(app);
    if !presenting {
        crate::select_other::close(app);
    }
    let shared_chat = app.preferences.agent_shared_session;
    let reveals = crate::browser::take_reveals(app);
    // A playing filter stops with its tab, unwritten: on the way back it would jump on by the
    // whole time away.
    if !presenting && let Some(card) = app.tree.cloud_panel.as_mut() {
        card.play = None;
    }
    let picks = crate::browser::take_picks(app);
    let stand_up = crate::stand_up::take_offer(app, presenting);
    let mut shared_follow_held = Vec::new();
    let follow_targeted = !presenting
        && !shared_chat
        && app.agent_chat.target_tab() == Some(slot.tab)
        && slot.agent_chat.items.is_empty()
        && !slot.agent_chat.has_active_turn()
        && slot.agent_chat.backend.is_none();
    if !presenting {
        crate::forms_prototype::leave_document(app);
        crate::select_other::close(app);
        crate::semantic_content::leave_document(app);
        if crate::render_workspace::active(app) {
            let _ = crate::render_workspace::enter(app, false);
        }
        crate::timeline::stop_playback(app);
        crate::sketch_text_move::cancel_drag(app);
        crate::dim_view::cancel();
        crate::viewport::leave_drags(app);
        app.cancel_view_animation();
        app.viewport.orbit_free = None;
        app.preview.reset();
        crate::agent_chat::leave_hole_review(app);
        app.viewport.hover = None;
        crate::design_properties::close_object(app);
        crate::sketch_attachment_ui::clear(app);
        let mut held = Vec::new();
        if shared_chat || follow_targeted {
            if app.agent_chat.following_document || follow_targeted {
                let target_tab = app.agent_chat.target_tab();
                crate::agent_chat::merge_active_turn_for_switch_with_incoming(app, &mut slot.session, slot.tab);
                if let Some(turn) = app.agent_chat.active_turn() {
                    let take_held = |held: &mut std::collections::VecDeque<crate::control::ControlRequest>, out: &mut Vec<_>| {
                        let mut kept = std::collections::VecDeque::new();
                        while let Some(req) = held.pop_front() {
                            if req.chat_turn.as_ref().is_some_and(|t| std::sync::Arc::ptr_eq(t, &turn)) {
                                out.push(req);
                            } else {
                                kept.push_back(req);
                            }
                        }
                        *held = kept;
                    };
                    match target_tab {
                        Some(tab) if tab != app.docs.current_tab() => {
                            if tab == slot.tab {
                                take_held(&mut slot.jobs.chat_jobs.held, &mut held);
                            } else if let Some(bg_slot) = app.docs.slot_for_tab_mut(tab) {
                                take_held(&mut bg_slot.jobs.chat_jobs.held, &mut held);
                            }
                        }
                        _ => take_held(&mut app.chat_jobs.held, &mut held),
                    }
                }
            } else if !app.agent_chat.has_active_turn() {
                crate::agent_chat::leave_document(app);
            }
        }
        if ((!shared_chat && !follow_targeted) || (!app.agent_chat.following_document && app.agent_chat.is_busy_on_tab(app.docs.current_tab())))
            && let Some(turn) = app.agent_chat.active_turn()
        {
            if let Some(extracted) = app.agent.take_chat_job(&turn) {
                match extracted {
                    crate::agent_cursor::ExtractedChatJob::Job(job) if app.chat_jobs.job.is_none() => {
                        app.chat_jobs.job = Some(*job);
                    }
                    crate::agent_cursor::ExtractedChatJob::Job(job) => {
                        if let Some(req) = job.into_requeued_request() {
                            app.chat_jobs.held.push_front(req);
                        }
                    }
                    crate::agent_cursor::ExtractedChatJob::Held(req) => {
                        app.chat_jobs.held.push_front(req);
                    }
                }
            }
            app.shots.refuse_turn(&turn, crate::control::background_screenshot_refusal());
        }
        app.edit_anchor_hint = None;
        shared_follow_held = held;
    }
    if !presenting {
        // A joint drag's shown frame stands for this design: it must not stay with the
        // session, and no drag goes on into the design that comes in.
        crate::joint_drag::leave(app);
        if cable_applying(app, app.docs.active) {
            // An Apply must never land on a hidden design, even with keep-work enabled.
            crate::cable_route::cancel(app);
        } else if let Some(draft) = app.cable_route.as_mut() {
            draft.cancel_drag();
            draft.hover_edge(None);
        }
        crate::occurrence_rotate::stop(app);
        crate::control_joint_drive::discard(app);
    }
    let work = take_work(app, presenting);
    let outgoing_view = app.docs.views.active().id;
    let mut outgoing_navigation = ViewLook::from_ui(&app.ui);
    outgoing_navigation.motion.swap(app);
    app.docs.navigation.insert(outgoing_view, outgoing_navigation);
    // Tile slots are local to the shown design. Drop cached CPU scenes on both the outgoing and
    // incoming tabs so background tabs do not retain stale `GpuScene` copies (#23914).
    for look in app.docs.navigation.values_mut() {
        look.scenes = Default::default();
    }
    for look in slot.navigation.values_mut() {
        look.scenes = Default::default();
    }
    let incoming_view = slot.views.active().id;
    if let Some(mut look) = slot.navigation.remove(&incoming_view) {
        look.swap(app);
    } else {
        crate::viewport::ViewScenes::default().swap(&mut app.viewport);
    }
    let outgoing_chat = if shared_chat {
        app.docs.parked_agent_chat.replace(Box::new(slot.agent_chat)).map_or_else(Default::default, |chat| *chat)
    } else if follow_targeted {
        app.docs.parked_agent_chat = None;
        slot.agent_chat
    } else {
        app.docs.parked_agent_chat = None;
        app.agent_chat.swap_document(&mut slot.agent_chat);
        slot.agent_chat
    };
    let _ = app.docs.active_tab();
    let out_rev = app.session.revision;
    let mut out = DocSlot {
        session: std::mem::replace(&mut app.session, slot.session),
        autosave: app.autosave.as_mut().and_then(|a| std::mem::replace(&mut a.active, slot.autosave)),
        big_operation: std::mem::replace(&mut app.big_operation, slot.big_operation),
        cam: std::mem::replace(&mut app.cam, slot.cam),
        forms: Some(std::mem::take(&mut app.forms_prototype)),
        pending_feature_edit: std::mem::replace(&mut app.pending_feature_edit, slot.pending_feature_edit),
        pre_sketch_cam: std::mem::replace(&mut app.pre_sketch_cam, slot.pre_sketch_cam),
        pre_extrude_cam: std::mem::replace(&mut app.pre_extrude_cam, slot.pre_extrude_cam),
        sketch_last_views: std::mem::replace(&mut app.sketch_last_views, slot.sketch_last_views),
        pre_sketch_component: std::mem::replace(&mut app.pre_sketch_component, slot.pre_sketch_component),
        pre_edit_component: std::mem::replace(&mut app.pre_edit_component, slot.pre_edit_component),
        view: take_view(app),
        reveals,
        picks,
        stand_up,
        agent_chat: outgoing_chat,
        link_stamps: std::mem::replace(&mut app.docs.link_stamps, slot.link_stamps),
        link_scope: std::mem::replace(&mut app.docs.link_scope, slot.link_scope),
        edit_in_place: std::mem::replace(&mut app.edit_in_place.active, slot.edit_in_place),
        work,
        jobs: app.swap_jobs(slot.jobs),
        kernel_rebuild_owed: false,
        tab: std::mem::replace(&mut app.docs.active_tab, slot.tab),
        views: std::mem::replace(&mut app.docs.views, slot.views),
        inspect: std::mem::replace(&mut app.docs.inspect, slot.inspect),
        navigation: std::mem::replace(&mut app.docs.navigation, slot.navigation),
        fit: false,
        restore_views: std::mem::replace(&mut app.docs.restore_views, slot.restore_views),
    };
    for req in shared_follow_held.into_iter().rev() {
        app.chat_jobs.held.push_front(req);
    }
    crate::browser::restore_reveals(app, slot.reveals);
    // The picks are this design's own: what was picked in the other one is named by numbers every
    // design reuses, so Copy and Delete must never act on it here (#6990).
    crate::browser::restore_picks(app, slot.picks);
    crate::stand_up::restore_offer(app, slot.stand_up);
    // Only the displayed design owns the process-wide crash replay journal.
    app.session.crash_journal = out.session.crash_journal;
    out.session.crash_journal = false;
    put_view(app, slot.view);
    // Preferences the session holds go with the user, not the tab (#680).
    app.session.auto_project = out.session.auto_project;
    app.session.project_construction = out.session.project_construction;
    app.session.set_validation(out.session.validation());
    // So does the host's pre-command check: every tab is held to it.
    app.session.set_command_check(out.session.command_check());
    app.session.set_single_surface_analysis(app.preferences.single_surface_analysis);
    crate::print_face_ui::sync(&mut app.session, &app.preferences);
    // So do the plugin approvals, the plugins turned off and the plugin limits (#23499). The
    // incoming design's copy dates from when it was last shown, and after a control request the
    // app saves the shown design's approvals when they differ from the preferences. No files are
    // read here: a window popped out from another tab brings that design in for every frame.
    crate::plugins::apply_policy(&mut app.session, &app.preferences);
    // The incoming design's plugin panels: the Model tab reads the installed plugins once, not on
    // every frame, so it no longer syncs them when the design comes to the front (#21594).
    solidcraft_engine::plugin::sync_panels(&mut app.session);
    // Views cache by revision: the incoming design must not look unchanged.
    let before = app.session.revision;
    if !presenting {
        app.session.invalidate_view(out_rev);
        app.jobs_view_changed(before, app.session.revision);
    }
    if !presenting && (shared_chat || follow_targeted) {
        if app.agent_chat.following_document || follow_targeted {
            crate::agent_chat::rebind_and_continue_in_document(app);
        } else if !app.agent_chat.has_active_turn() {
            crate::agent_chat::continue_in_document(app);
        }
    }
    crate::browser::forget_found(app);
    put_work(app, slot.work);
    if let Some(forms) = slot.forms {
        app.forms_prototype = forms;
        crate::forms_prototype::resume_document(app);
    } else {
        crate::forms_prototype::opened(app);
    }
    if presenting && app.docs.restore_views {
        // Protect the root spec before a passive child paint parks its camera.
        // Applying a workspace here would change the passive receiver.
        let view = app.docs.views.active().clone();
        show_look(app, &view);
    }
    out
}

/// Move tab `from` to place `to`, the tabs between shifting over (#3187); each design keeps its
/// state and the active one stays active. Not while a "save changes?" prompt is open or tabs are
/// being closed one after another (their tab numbers would change under them).
pub fn move_tab(app: &mut SolveApp, from: usize, to: usize) {
    let n = app.docs.slots.len();
    if from >= n || to >= n || from == to || app.docs.save_prompt_busy() {
        return;
    }
    let slot = app.docs.slots.remove(from);
    app.docs.slots.insert(to, slot);
    app.docs.active = moved_index(app.docs.active, from, to);
}

/// Where the tab at `i` ends up when the tab at `from` moves to `to`.
pub fn moved_index(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < i && i <= to {
        i - 1
    } else if to <= i && i < from {
        i + 1
    } else {
        i
    }
}

/// Whether leaving the design shown for another tab cancels an OK not done yet: it goes with its dialog ([`take_work`]).
pub(crate) fn cuts_off_ok(app: &SolveApp) -> bool {
    let held = !app.preferences.keep_work_on_tab_switch && app.dialog.as_ref().is_some_and(crate::weld_wait::ok_held);
    app.applying.is_some() || held
}

/// Make tab `i` the active design.
pub fn switch(app: &mut SolveApp, i: usize) {
    if app.file_picker_busy() {
        return;
    }
    let over_home = std::mem::replace(&mut app.home.open, false);
    // A single design has no slots: its tab is still tab 0.
    if i >= app.docs.count() {
        return;
    }
    if i == app.docs.active {
        // Only over the start page does this show the design again: what its Assistant finished is
        // then seen. A design already in view (a click on its tab, a save prompt) keeps the mark.
        if over_home {
            app.agent_chat.unread_done = false;
        }
        return;
    }
    // Its close waits for a save, which waits for a weld's bead: left meanwhile, it is not closed. (It is saved when
    // it is shown again.)
    if app.docs.saving && crate::weld_wait::save_waits(app) {
        save_dropped(app);
    }
    let Some(incoming) = app.docs.slots.get_mut(i).and_then(Option::take) else {
        return;
    };
    let cut_off = cuts_off_ok(app);
    let prev_tab = app.docs.active_tab();
    let incoming_tab = incoming.tab;
    crate::linked_source::note_unread(app);
    let fit = incoming.fit;
    let mut out = swap_in(app, incoming, false);
    let busy_elsewhere = is_tab_busy_elsewhere(app, out.tab, out.session.uid);
    out.release_background_forms_if_idle(busy_elsewhere);
    // Showing the tab is seeing what its Assistant finished meanwhile.
    app.agent_chat.unread_done = false;
    // Give up the old design's renames now, before an editor drawn later in this frame commits one.
    give_up_renames_of_other_designs(app);
    // A network question pending for the old design is about its links; its answer must not act
    // on this one.
    app.network_prompt = None;
    // The other cards of the menus are about the old design as well. (A Delete asked there keeps its card: it knows its
    // design, and waits until that is shown again.)
    app.menu.link_copies = None;
    app.menu.joint_move_warning = None;
    crate::open_meshing::resume_if_cold(app, false);
    if fit && !app.docs.restore_views {
        app.fit_view();
        crate::open_meshing::frame_on_finish(app);
    }
    let a = app.docs.active;
    if let Some(s) = app.docs.slots.get_mut(a) {
        *s = Some(out);
    }
    app.docs.active = i;
    app.docs.note_recent_tab(prev_tab);
    app.docs.note_recent_tab(incoming_tab);
    // Closing several tabs, quitting, or a "save changes?" for this tab goes through them, and a
    // save then must not wait for a read: what they missed waits for their return.
    // An assembly reading its links for a part edited in place takes them all up once it is done.
    if !app.docs.save_prompt_busy() && crate::edit_in_place::refreshing_assembly(app).is_none() && !app.edit_in_place.rolling_back() {
        crate::linked_source::update_changed(app);
    }
    crate::edit_in_place::attach(app);
    if std::mem::take(&mut app.docs.restore_views) {
        let view = app.docs.views.active().clone();
        apply_recalled_view(app, &view);
    }
    // The design comes back as the app shows it: a Render view it was left in shows only if the
    // workspace came back too (`put_work`).
    sync_views(app);
    crate::plugin_events::observe(app);
    if cut_off {
        app.set_localized_status(tr!("ui.weld.ok_cut_off").to_string(), true);
    }
}

/// Show the next design tab (`forward`) or the previous one, going round from the last to the
/// first (Ctrl+Tab and Ctrl+Shift+Tab, #8565). Not while tabs are being closed one after another
/// or a "save changes?" prompt is open, as for `move_tab`.
pub fn cycle(app: &mut SolveApp, forward: bool) {
    let n = app.docs.slots.len();
    if n < 2 || app.docs.save_prompt_busy() {
        return;
    }
    let a = app.docs.active;
    switch(app, if forward { (a + 1) % n } else { (a + n - 1) % n });
}

fn tab_for_index(app: &SolveApp, index: usize) -> Option<u64> {
    if index == app.docs.active { Some(app.docs.current_tab()) } else { app.docs.slots.get(index).and_then(Option::as_ref).map(|slot| slot.tab) }
}

/// Cycle the active Assistant turn's target tab without switching the visible foreground tab
/// (`agent_follow_opened_tabs == false` in shared-session mode).
pub(crate) fn cycle_background(app: &mut SolveApp, forward: bool) {
    let n = app.docs.slots.len();
    if n < 2 || app.docs.save_prompt_busy() {
        return;
    }
    let tool_turn = crate::agent_chat::dispatching_turn(app);
    let origin_tab = tool_turn
        .as_ref()
        .and_then(|turn| crate::agent_chat::turn_target_tab(app, turn))
        .or_else(|| app.agent_chat.target_tab())
        .unwrap_or_else(|| app.docs.current_tab());
    let current_idx = (0..n).find(|&idx| tab_for_index(app, idx) == Some(origin_tab)).unwrap_or(app.docs.active);
    let next_idx = if forward { (current_idx + 1) % n } else { (current_idx + n - 1) % n };
    let Some(tab_id) = tab_for_index(app, next_idx) else {
        return;
    };
    if let Some(turn) = tool_turn.as_ref() {
        crate::agent_chat::rebind_turn_to_background_tab_for(app, turn, tab_id);
    } else {
        crate::agent_chat::rebind_turn_to_background_tab(app, tab_id);
    }
}

/// Make the app show `view` of the shown design: the one place a view change reaches the app, so
/// a new kind plugs in here. Model leaves the render workspace; Render enters the
/// render workspace. Sheet and Animation have no workspace yet and change nothing: enter theirs
/// here when they exist.
pub fn apply_view(app: &mut SolveApp, view: &DesignView) {
    if app.preferences.workspace_follows_view {
        if let Err(error) = crate::workspace::apply_focused_view(app, view) {
            app.set_status(error, true);
        }
        return;
    }
    match view.kind {
        ViewKind::Model => {
            if crate::render_workspace::active(app) {
                enter_workspace(app, false);
            }
        }
        ViewKind::Render => enter_workspace(app, true),
        ViewKind::Sheet => {
            if let Err(error) = crate::sheet_views::focus(app, view) {
                app.set_status(error, true);
            }
        }
        ViewKind::Animation => {}
    }
}

/// Enter the render workspace (`render`) or leave it, saying in the status why it could not.
fn enter_workspace(app: &mut SolveApp, render: bool) {
    if let Err(e) = crate::render_workspace::enter(app, render) {
        app.set_status(e, true);
    }
}

/// Reflect the render workspace in the active view. Sketch editing stays in the current Model
/// view and never creates a sub-tab. With the strip and switcher hidden, no view is opened here.
pub(crate) fn sync_views(app: &mut SolveApp) {
    if app.preferences.workspace_follows_view {
        return;
    }
    let shown = if crate::render_workspace::active(app) { Some((ViewKind::Render, None)) } else { None };
    let prefs = DesignTabPrefs::from(&app.preferences);
    // The Sketch ribbon shows because a sketch is open, not because the person left the Render
    // view: another view editing a sketch keeps the Render view the ground.
    let editing_elsewhere = app.session.sketching_view.is_some_and(|owner| owner != app.docs.views.active().id);
    let views = &mut app.docs.views;
    let before = views.active().id;
    match shown {
        Some((kind, subject)) => {
            if prefs.opens_views_by_itself() && prefs.opens_sub_tab(kind) && (views.active().kind != kind || views.active().subject != subject) {
                views.open(kind, subject, prefs.reuse_views);
            }
        }
        None if views.active().kind == ViewKind::Render && !editing_elsewhere => {
            let model = views.views().iter().find(|view| view.kind == ViewKind::Model).map(|view| view.id);
            if !model.is_some_and(|model| views.activate(model)) {
                views.open(ViewKind::Model, None, true);
            }
        }
        None => {}
    }
    let after = views.active().id;
    if before != after {
        switch_navigation(app, before, after);
    }
}

/// Change the shown design's views with `change`; when that changes the active view, the app
/// shows the new one ([`apply_view`]).
pub(crate) fn change_views<T>(app: &mut SolveApp, change: impl FnOnce(&mut ViewSet) -> T) -> T {
    let before = app.docs.views.active().id;
    keep_look(app);
    let result = change(&mut app.docs.views);
    app.docs.navigation.retain(|id, _| app.docs.views.has_open_or_closed(*id) || app.view_windows.keeps_view(app.docs.active_tab, *id));
    let active = app.docs.views.active();
    if active.id != before {
        let active = active.clone();
        crate::workspace::remember_view(app, before);
        switch_navigation(app, before, active.id);
        let perspective = app.ui.perspective;
        apply_view(app, &active);
        if active.kind == ViewKind::Model {
            // Leaving Render restores the Model projection from which it was entered.
            // An explicitly selected Model view already supplied its own projection.
            app.ui.perspective = perspective;
        }
        show_look(app, &active);
    }
    if let Err(error) = crate::sketch_view::sync(app) {
        app.set_status(error, true);
    }
    crate::drawing_sheet_page::retire_closed(app);
    result
}

/// The section and analyses each view of a design shows, by view id: a view that was never left
/// has none and shows what the design shows now.
pub(crate) type ViewInspect = std::collections::HashMap<u64, solidcraft_engine::InspectState>;

/// Runtime navigation state belongs to the view, including a gesture or animation in progress.
type ViewNavigation = std::collections::HashMap<u64, ViewLook>;

#[derive(Clone, Copy)]
struct ViewOptions {
    show_grid: bool,
    ground_shadow: bool,
    show_navigation_bar: bool,
    tool_cursor: bool,
    perspective: bool,
    up_axis: solidcraft_viewport::UpAxis,
    auto_ortho_faces: bool,
    visual_style: u8,
    last_shaded_style: u8,
    view_angles_lock_yaw: bool,
    view_angles_lock_pitch: bool,
    view_angles_lock_roll: bool,
}

struct ViewLook {
    options: ViewOptions,
    motion: ViewMotion,
    scenes: crate::viewport::ViewScenes,
}

impl ViewOptions {
    fn from_ui(ui: &crate::UiState) -> Self {
        Self {
            show_grid: ui.show_grid,
            ground_shadow: ui.ground_shadow,
            show_navigation_bar: ui.show_navigation_bar,
            tool_cursor: ui.tool_cursor,
            perspective: ui.perspective,
            up_axis: ui.up_axis,
            auto_ortho_faces: ui.auto_ortho_faces,
            visual_style: ui.visual_style,
            last_shaded_style: ui.last_shaded_style,
            view_angles_lock_yaw: ui.view_angles_lock_yaw,
            view_angles_lock_pitch: ui.view_angles_lock_pitch,
            view_angles_lock_roll: ui.view_angles_lock_roll,
        }
    }

    fn swap(&mut self, ui: &mut crate::UiState) {
        std::mem::swap(&mut self.show_grid, &mut ui.show_grid);
        std::mem::swap(&mut self.ground_shadow, &mut ui.ground_shadow);
        std::mem::swap(&mut self.show_navigation_bar, &mut ui.show_navigation_bar);
        std::mem::swap(&mut self.tool_cursor, &mut ui.tool_cursor);
        std::mem::swap(&mut self.perspective, &mut ui.perspective);
        std::mem::swap(&mut self.up_axis, &mut ui.up_axis);
        std::mem::swap(&mut self.auto_ortho_faces, &mut ui.auto_ortho_faces);
        std::mem::swap(&mut self.visual_style, &mut ui.visual_style);
        std::mem::swap(&mut self.last_shaded_style, &mut ui.last_shaded_style);
        std::mem::swap(&mut self.view_angles_lock_yaw, &mut ui.view_angles_lock_yaw);
        std::mem::swap(&mut self.view_angles_lock_pitch, &mut ui.view_angles_lock_pitch);
        std::mem::swap(&mut self.view_angles_lock_roll, &mut ui.view_angles_lock_roll);
    }
}

impl ViewLook {
    fn from_ui(ui: &crate::UiState) -> Self {
        Self { options: ViewOptions::from_ui(ui), motion: ViewMotion::default(), scenes: Default::default() }
    }

    fn swap(&mut self, app: &mut SolveApp) {
        self.options.swap(&mut app.ui);
        self.motion.swap(app);
        self.scenes.swap(&mut app.viewport);
    }
}

/// The gesture state used by the one navigation path while this view is in the app.
#[derive(Default)]
struct ViewMotion {
    sketch_camera_target: Option<Camera>,
    cam_anim: Option<solidcraft_viewport::CameraAnim>,
    pending_fit: Option<(Camera, solidcraft_engine::geom::Aabb3, bool, bool)>,
    fit_waits: u32,
    axis_drag: Option<egui::Pos2>,
    axis_warp: Option<egui::Pos2>,
    nav: Option<crate::viewport::NavMode>,
    primary_nav: Option<crate::viewport::NavMode>,
    zoom_shortcut_drag: bool,
    modifier_nav: Option<(crate::viewport::NavMode, egui::Pos2)>,
    nav_toggle: Option<crate::viewport::NavMode>,
    nav_toggle_at: Option<egui::Pos2>,
    button_nav: Option<crate::viewport::ButtonNav>,
    orbit_circle_entered: bool,
    chord_latched: bool,
    chord_press: bool,
    chord_origin: Option<egui::Pos2>,
    centred_pivot: Option<solidcraft_kernel::api::Vec3>,
    right_drag: bool,
    orbit_pivot: Option<cad_values::Vec3>,
    orbit_pivot_at: Option<egui::Pos2>,
    twist_pivot: Option<cad_values::Vec3>,
    twist_last: Option<f64>,
    orbit_from: Option<crate::navigation::OrbitFrom>,
    cursor_wrap: Option<egui::Vec2>,
    orbit_free: Option<Camera>,
    spin: bool,
    spin_pivot: Option<cad_values::Vec3>,
    spin_pivot_at: Option<egui::Pos2>,
    wheel_zoom_raw_until_idle: bool,
    trackpad_until_idle: bool,
    trackpad_gesture: bool,
    trackpad_gesture_bracketed: bool,
    trackpad_coast: crate::navigation::TrackpadCoast,
    device_pivot: Option<cad_values::Vec3>,
    kept_selection_pivot: Option<(Vec<solidcraft_engine::Sel>, cad_values::Vec3)>,
    key_hold: Option<crate::navigation::KeyHold>,
    mouse: Option<egui::Pos2>,
    hover: Option<crate::viewport::Hit>,
    select_other: crate::select_other::State,
}

impl ViewMotion {
    fn swap(&mut self, app: &mut SolveApp) {
        std::mem::swap(&mut self.sketch_camera_target, &mut app.sketch_camera_target);
        std::mem::swap(&mut self.cam_anim, &mut app.cam_anim);
        std::mem::swap(&mut self.pending_fit, &mut app.pending_fit);
        std::mem::swap(&mut self.fit_waits, &mut app.fit_waits);
        std::mem::swap(&mut self.axis_drag, &mut app.viewport.axis_drag);
        std::mem::swap(&mut self.axis_warp, &mut app.viewport.axis_warp);
        std::mem::swap(&mut self.nav, &mut app.viewport.nav);
        std::mem::swap(&mut self.primary_nav, &mut app.viewport.primary_nav);
        std::mem::swap(&mut self.zoom_shortcut_drag, &mut app.viewport.zoom_shortcut_drag);
        std::mem::swap(&mut self.modifier_nav, &mut app.viewport.modifier_nav);
        std::mem::swap(&mut self.nav_toggle, &mut app.viewport.nav_toggle);
        std::mem::swap(&mut self.nav_toggle_at, &mut app.viewport.nav_toggle_at);
        std::mem::swap(&mut self.button_nav, &mut app.viewport.button_nav);
        std::mem::swap(&mut self.orbit_circle_entered, &mut app.viewport.orbit_circle_entered);
        std::mem::swap(&mut self.chord_latched, &mut app.viewport.chord_latched);
        std::mem::swap(&mut self.chord_press, &mut app.viewport.chord_press);
        std::mem::swap(&mut self.chord_origin, &mut app.viewport.chord_origin);
        std::mem::swap(&mut self.centred_pivot, &mut app.viewport.centred_pivot);
        std::mem::swap(&mut self.right_drag, &mut app.viewport.right_drag);
        std::mem::swap(&mut self.orbit_pivot, &mut app.viewport.orbit_pivot);
        std::mem::swap(&mut self.orbit_pivot_at, &mut app.viewport.orbit_pivot_at);
        std::mem::swap(&mut self.twist_pivot, &mut app.viewport.twist_pivot);
        std::mem::swap(&mut self.twist_last, &mut app.viewport.twist_last);
        std::mem::swap(&mut self.orbit_from, &mut app.viewport.orbit_from);
        std::mem::swap(&mut self.cursor_wrap, &mut app.viewport.cursor_wrap);
        std::mem::swap(&mut self.orbit_free, &mut app.viewport.orbit_free);
        std::mem::swap(&mut self.spin, &mut app.viewport.spin);
        std::mem::swap(&mut self.spin_pivot, &mut app.viewport.spin_pivot);
        std::mem::swap(&mut self.spin_pivot_at, &mut app.viewport.spin_pivot_at);
        std::mem::swap(&mut self.wheel_zoom_raw_until_idle, &mut app.viewport.wheel_zoom_raw_until_idle);
        std::mem::swap(&mut self.trackpad_until_idle, &mut app.viewport.trackpad_until_idle);
        std::mem::swap(&mut self.trackpad_gesture, &mut app.viewport.trackpad_gesture);
        std::mem::swap(&mut self.trackpad_gesture_bracketed, &mut app.viewport.trackpad_gesture_bracketed);
        std::mem::swap(&mut self.trackpad_coast, &mut app.viewport.trackpad_coast);
        std::mem::swap(&mut self.device_pivot, &mut app.viewport.device_pivot);
        std::mem::swap(&mut self.kept_selection_pivot, &mut app.viewport.kept_selection_pivot);
        std::mem::swap(&mut self.key_hold, &mut app.viewport.key_hold);
        std::mem::swap(&mut self.mouse, &mut app.viewport.mouse);
        std::mem::swap(&mut self.hover, &mut app.viewport.hover);
        std::mem::swap(&mut self.select_other, &mut app.viewport.select_other);
    }
}

fn switch_navigation(app: &mut SolveApp, before: u64, id: u64) {
    crate::select_other::close(app);
    let mut look = app.docs.navigation.remove(&id).unwrap_or_else(|| ViewLook::from_ui(&app.ui));
    look.swap(app);
    // A single view always uploads to slot zero, regardless of which sub-tab is shown.
    if !app.docs.views.is_tiled() {
        app.viewport.invalidate_view_uploads();
    }
    if app.docs.views.has_open_or_closed(before) {
        app.docs.navigation.insert(before, look);
    }
}

/// Find and select a design by its stable tab id, even after tabs move.
pub(crate) fn select_tab(app: &mut SolveApp, tab: u64) -> bool {
    if app.docs.current_tab() == tab {
        return true;
    }
    let Some(index) = app.docs.slots.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.tab == tab)) else {
        return false;
    };
    let Some(incoming) = app.docs.slots.get_mut(index).and_then(Option::take) else {
        return false;
    };
    let out = swap_in(app, incoming, true);
    if let Some(slot) = app.docs.slots.get_mut(app.docs.active) {
        *slot = Some(out);
    }
    app.docs.active = index;
    true
}

pub(crate) fn view_window_ids(app: &SolveApp) -> Vec<(u64, solidcraft_views::WindowId)> {
    std::iter::once((app.docs.current_tab(), &app.docs.views))
        .chain(app.docs.slots.iter().flatten().map(|slot| (slot.tab, &slot.views)))
        .flat_map(|(tab, views)| views.windows().iter().map(move |window| (tab, window.id)))
        .collect()
}

pub(crate) fn view_workspace(kind: ViewKind) -> &'static str {
    match kind {
        ViewKind::Render => "RENDER",
        ViewKind::Sheet => "DRAWING LAYOUT",
        _ => "MODEL",
    }
}

pub(crate) fn move_view_to_window(
    app: &mut SolveApp,
    id: u64,
    target: solidcraft_views::WindowTarget,
) -> Result<solidcraft_views::Moved, solidcraft_views::MoveError> {
    keep_look(app);
    let before = app.docs.views.active().id;
    let moved = app.docs.views.move_to_window(id, target)?;
    if before != app.docs.views.active().id {
        let active = app.docs.views.active().clone();
        switch_navigation(app, before, active.id);
        apply_view(app, &active);
        show_look(app, &active);
    }
    Ok(moved)
}

#[cfg(test)]
pub(crate) fn detach_view(app: &mut SolveApp, id: u64) -> Option<ViewSet> {
    keep_look(app);
    let before = app.docs.views.active().id;
    let detached = app.docs.views.detach(id)?;
    if before == id {
        park_navigation(app, before);
        let active = app.docs.views.active().clone();
        apply_view(app, &active);
        show_active_look(app);
    }
    Some(detached)
}

fn park_navigation(app: &mut SolveApp, id: u64) {
    let mut look = ViewLook::from_ui(&app.ui);
    look.swap(app);
    app.docs.navigation.insert(id, look);
}

pub(crate) fn park_active_look(app: &mut SolveApp) {
    keep_look(app);
    let id = app.docs.views.active().id;
    park_navigation(app, id);
}

pub(crate) fn show_active_look(app: &mut SolveApp) {
    let view = app.docs.views.active().clone();
    if let Some(mut look) = app.docs.navigation.remove(&view.id) {
        look.swap(app);
    }
    if view.kind == ViewKind::Render {
        crate::render_workspace::focus_view_framing(app, view.id);
    }
    if view.kind == ViewKind::Render
        && let Some(camera) = app.render_workspace.view.render_camera
    {
        app.cam = camera;
    }
    show_look(app, &view);
}

/// Put a window's view strip back when the window closes or its drawing finishes.
pub(crate) fn exchange_window_views(app: &mut SolveApp, tab: u64, views: &mut ViewSet) {
    if app.docs.current_tab() == tab {
        std::mem::swap(&mut app.docs.views, views);
    } else if let Some(slot) = app.docs.slots.iter_mut().flatten().find(|slot| slot.tab == tab) {
        std::mem::swap(&mut slot.views, views);
        if let Some(spec) = slot.views.active().spec {
            slot.cam = spec.camera;
        }
    }
}

pub(crate) fn put_view_window(app: &mut SolveApp, tab: u64, window: solidcraft_views::PopOut) {
    if app.docs.current_tab() == tab {
        app.docs.views.put_window(window);
    } else if let Some(slot) = app.docs.slots.iter_mut().flatten().find(|slot| slot.tab == tab) {
        slot.views.put_window(window);
    }
}

#[cfg(test)]
pub(crate) fn reattach_window_views(app: &mut SolveApp, tab: u64, views: ViewSet) {
    if app.docs.current_tab() == tab {
        app.docs.views.reattach(views);
    } else if let Some(slot) = app.docs.slots.iter_mut().flatten().find(|slot| slot.tab == tab) {
        slot.views.reattach(views);
    }
}

/// Keep how the shown Model view looks at the design (its camera) with that view, so it comes back
/// as it was left: two Model views of one design are two angles, not one.
pub(crate) fn keep_look(app: &mut SolveApp) {
    let active = app.docs.views.active();
    if matches!(active.kind, ViewKind::Model | ViewKind::Render) {
        let id = active.id;
        let model = active.kind == ViewKind::Model;
        app.docs.views.set_spec(id, solidcraft_viewport::ViewSpec::new(app.cam));
        if model {
            app.docs.inspect.insert(id, app.session.inspect());
        } else {
            crate::render_workspace::park_view_framing(app, id);
        }
    }
}

/// Show `view` from the angle it was left at. A view that was never left (a new one) keeps the
/// angle the design looks from now.
fn show_look(app: &mut SolveApp, view: &DesignView) {
    if matches!(view.kind, ViewKind::Model | ViewKind::Render)
        && let Some(spec) = view.spec
    {
        // Live options can already contain a new projection while this saved
        // camera still has the previous frame's fov. Restoring the camera must
        // not overwrite those pending options.
        app.cam = spec.camera;
    }
    if view.kind == ViewKind::Model
        && let Some(state) = app.docs.inspect.get(&view.id)
    {
        app.session.set_inspect(state.clone());
    }
}

/// Apply a recalled workspace after its initialized runtime options were restored.
fn apply_recalled_view(app: &mut SolveApp, view: &DesignView) {
    let projection = (app.ui.perspective, app.ui.up_axis);
    apply_view(app, view);
    (app.ui.perspective, app.ui.up_axis) = projection;
    show_look(app, view);
    if view.kind == ViewKind::Model && view.spec.is_some() {
        keep_opened_camera(app);
    }
}

/// A design just opened from its file comes up at its own Home view (Set Current View as Home,
/// saved with it), as whoever set it left it for the next person to open it, not at the iso view
/// (#28968). The views it is remembered with ([`design_opened`]) come after this and win.
pub(crate) fn show_opened_home(app: &mut SolveApp) {
    let Some(home) = own_home(&app.session, app.ui.up_axis) else { return };
    app.cam = home;
    keep_opened_camera(app);
}

/// The design's own Home view, when it has one a view can be drawn from, seen as it was set in
/// the world's up axis `up` of whoever opens it: one set with Y up, opened where Z is up, shows
/// the same picture instead of being turned to the iso view by the change of up axis, and the
/// opener's up axis stays theirs.
fn own_home(session: &Session, up: solidcraft_viewport::UpAxis) -> Option<Camera> {
    let home = solidcraft_engine::view::home_view(session).filter(Camera::is_valid)?;
    if home.up == up {
        return Some(home);
    }
    let (right, _, back) = home.basis();
    let turned = Camera { up, ..home };
    turned.with_frame(right, back).filter(Camera::is_valid)
}

/// A design opened in a tab behind the shown one comes up at its own Home view when it is shown,
/// as one opened in front does ([`show_opened_home`]), instead of being framed then.
fn home_when_shown(slot: &mut DocSlot, up: solidcraft_viewport::UpAxis) {
    if let Some(home) = own_home(&slot.session, up) {
        slot.cam = home;
        slot.fit = false;
    }
}

/// [`home_when_shown`] for the design just opened behind, in the tab of session `uid`.
pub(crate) fn opened_behind(app: &mut SolveApp, uid: u64) {
    let up = app.ui.up_axis;
    if let Some(slot) = app.docs.slots.iter_mut().flatten().find(|slot| slot.session.uid == uid) {
        home_when_shown(slot, up);
    }
}

/// The camera an opened design shows now is shown as it is. The framing the open asked for, the
/// app's first one in a new session, and the one the open makes once its parts are meshed would
/// each keep its direction but change its zoom and centre (#23271).
fn keep_opened_camera(app: &mut SolveApp) {
    app.pending_fit = None;
    app.fitted = true;
    crate::open_meshing::keep_camera(app);
    app.docs.camera_recalled = true;
}

/// Run `draw` with the Model view `id` standing in for the shown one: its camera and analyses are
/// the app's while `draw` runs, and what `draw` left them as (an orbit, a dragged cut) is kept with
/// that view. The shown view's own come back afterwards. This is how the views of a tiled window
/// are each drawn and handled by the one viewport code.
pub(crate) fn with_view_look<T>(app: &mut SolveApp, id: u64, draw: impl FnOnce(&mut SolveApp) -> T) -> T {
    if id == app.docs.views.active().id {
        return draw(app);
    }
    let Some(view) = app.docs.views.get(id).cloned() else { return draw(app) };
    if !matches!(view.kind, ViewKind::Model | ViewKind::Render) {
        // Sheet canvases own their Page camera and receiver scope. Preserve the
        // tile identity without publishing the Model camera into their specs.
        let previous_compass = app.viewport.compass_view.replace(id);
        let out = draw(app);
        app.viewport.compass_view = previous_compass;
        return out;
    }
    let shown = (app.cam, app.session.inspect());
    let mut look = app.docs.navigation.remove(&id).unwrap_or_else(|| {
        let mut look = ViewLook::from_ui(&app.ui);
        // A Render view never shown yet starts with the projection of its own saved lens, as a
        // restored one does, so painting it does not re-project that lens to the app options.
        if view.kind == ViewKind::Render
            && let Some(spec) = view.spec
        {
            look.options.perspective = spec.camera.fov > 0.0;
        }
        look
    });
    look.swap(app);
    show_look(app, &view);
    let previous_compass = app.viewport.compass_view.replace(id);
    let out = draw(app);
    app.viewport.compass_view = previous_compass;
    app.docs.views.set_spec(id, solidcraft_viewport::ViewSpec::new(app.cam));
    app.docs.inspect.insert(id, app.session.inspect());
    look.swap(app);
    app.docs.navigation.insert(id, look);
    app.cam = shown.0;
    app.session.set_inspect(shown.1);
    out
}

/// Run a sketch camera transition in its owner, even when another native window is drawing.
pub(crate) fn with_sketch_camera<T>(app: &mut SolveApp, id: u64, change: impl FnOnce(&mut SolveApp) -> T) -> Option<T> {
    let view = crate::view_windows::layout_views(app).into_iter().find(|(_, view)| view.id == id).map(|(_, view)| view.clone())?;
    let painted = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    if painted == id {
        return Some(change(app));
    }
    let shown = app.cam;
    let mut look = app.docs.navigation.remove(&id).unwrap_or_else(|| ViewLook::from_ui(&app.ui));
    look.swap(app);
    app.cam = view.spec.map_or(shown, |spec| spec.camera);
    let compass = app.viewport.compass_view.replace(id);
    let result = change(app);
    app.viewport.compass_view = compass;
    crate::view_windows::set_sketch_camera(app, id, app.cam);
    look.swap(app);
    app.docs.navigation.insert(id, look);
    app.cam = shown;
    Some(result)
}

/// Make the view `id` the shown one, keeping the look of the one it replaces.
pub(crate) fn focus_view(app: &mut SolveApp, id: u64) -> bool {
    activate_local_view(app, id)
}

/// Open a view of `kind` showing `subject` in the shown design and show it (`reuse`: one that
/// already has that kind and subject is shown instead, unless Preferences turn reuse off). Returns
/// the id of the view now active. When Preferences keep that kind out of sub-tabs, no view is
/// added: the design enters the state in the view already shown, which stays active.
pub fn view_open(app: &mut SolveApp, kind: ViewKind, subject: Option<String>, reuse: bool) -> u64 {
    let prefs = DesignTabPrefs::from(&app.preferences);
    if !app.preferences.workspace_follows_view && !prefs.opens_sub_tab(kind) {
        apply_view(app, &DesignView { editing: None, id: 0, kind, name: String::new(), subject, spec: None, compass: true });
        return app.docs.views.active().id;
    }
    change_views(app, |views| views.open(kind, subject, reuse && prefs.reuse_views))
}

/// Whether a remembered view of `kind` showing `subject` can be shown in `session`'s design again:
/// Sheet views return only while their exact sheet still exists.
fn can_restore(session: &Session, kind: ViewKind, subject: Option<&str>) -> bool {
    match kind {
        ViewKind::Model | ViewKind::Render => true,
        ViewKind::Sheet => crate::sheet_views::resolve_for_session(session, subject).is_some(),
        ViewKind::Animation => false,
    }
}

/// The views of design tab `i` to remember, by its file, when it is saved to a file and
/// Preferences ask for views to come back ([`restore_views_from`]).
fn views_to_remember(app: &SolveApp, i: usize) -> Option<(String, Value)> {
    if !app.preferences.design_reopen_views {
        return None;
    }
    let session = if i == app.docs.active { Some(&app.session) } else { app.docs.slots.get(i).and_then(Option::as_ref).map(|slot| &slot.session) };
    let (Some(path), Some(views)) = (session.and_then(|session| session.path.as_deref()), views_of(app, i)) else { return None };
    // Every design keeps its live camera, including one parked in a background slot.
    let mut views = views.clone();
    let camera = if i == app.docs.active { Some(app.cam) } else { app.docs.slots.get(i).and_then(Option::as_ref).map(|slot| slot.cam) };
    if views.active().kind == ViewKind::Model
        && let Some(camera) = camera
    {
        let id = views.active().id;
        views.set_spec(id, solidcraft_viewport::ViewSpec::new(camera));
    }
    // Persist views now; native placement restoration is a later slice.
    let windows: Vec<_> = views.windows().iter().map(|window| window.id).collect();
    for window in windows {
        views.close_window(window);
    }
    Some((path.to_owned(), views.to_json()))
}

/// Remember the views of design tab `i` where the app keeps them ([`Documents::view_memory`]).
pub(crate) fn remember_views(app: &mut SolveApp, i: usize) {
    let Some((path, views)) = views_to_remember(app, i) else { return };
    if let Err(e) = app.docs.view_memory.remember(&path, views) {
        log::warn!("could not remember the views of {path}: {e}");
    }
}

/// Remember the views of every open design: the browser page is going away without quitting
/// the app (closed, reloaded or left), so this is the last chance (#23271).
pub fn remember_all_views(app: &mut SolveApp) {
    for i in 0..app.docs.count() {
        remember_views(app, i);
    }
}

/// The browser's shell keeps the remembered views in the browser's storage: `saved` is what it
/// kept last time (none: nothing yet). From now on the views are remembered in memory, and
/// [`view_memory_to_save`] gives them back to keep.
pub fn use_host_view_memory(app: &mut SolveApp, saved: Option<&str>) {
    app.docs.view_memory = crate::view_memory::Store::Host(crate::view_memory::Host::load(saved));
}

/// The remembered views to keep in the host's storage: `saved_now` (what the storage holds now,
/// which another page of the app may have changed) with this page's changes on top. The host then
/// says whether its storage took them ([`view_memory_saved`]).
pub fn view_memory_to_save(app: &mut SolveApp, saved_now: Option<&str>) -> Option<String> {
    match &mut app.docs.view_memory {
        crate::view_memory::Store::Host(host) => host.pending_text(saved_now),
        _ => None,
    }
}

/// Whether the host's storage took what [`view_memory_to_save`] gave; if not, the changes stay
/// and are tried again with the next one.
pub fn view_memory_saved(app: &mut SolveApp, taken: bool) {
    if let crate::view_memory::Store::Host(host) = &mut app.docs.view_memory {
        host.saved(taken);
    }
}

/// Whether there are remembered views for the host to save now ([`view_memory_to_save`]).
pub fn view_memory_changed(app: &SolveApp) -> bool {
    matches!(&app.docs.view_memory, crate::view_memory::Store::Host(host) if host.changed())
}

/// Remember the views of design tab `i` in the folder `dir`.
#[cfg(test)]
fn remember_views_in(app: &SolveApp, i: usize, dir: &std::path::Path) {
    if let Some((path, views)) = views_to_remember(app, i) {
        crate::view_memory::remember_async(dir.to_owned(), path, views).unwrap();
    }
}

/// [`restore_views_from`] with what is remembered in `dir`.
#[cfg(test)]
fn restore_views_in(app: &mut SolveApp, path: &str, dir: &std::path::Path) {
    restore_views_from(app, path, crate::view_memory::recall(dir, path));
}

/// Give the design just opened from `path` the views it was closed with (`saved`): those that
/// can still be shown ([`can_restore`]). The design shown also shows its active one, whose kind
/// this returns; a design behind another tab, or one with nothing to restore, gives `None`.
fn restore_views_from(app: &mut SolveApp, path: &str, saved: Option<Value>) -> Option<ViewKind> {
    if !app.preferences.design_reopen_views {
        return None;
    }
    let session = session_at(app, path)?;
    let mut set = saved.and_then(|saved| crate::view_memory::restorable(&saved, |kind, subject| can_restore(session, kind, subject)))?;
    let windows: Vec<_> = set.windows().iter().map(|window| window.id).collect();
    for window in windows {
        set.close_window(window);
    }
    // Saved cameras initialize runtime options once. Subsequent UI changes are
    // authoritative even until the next frame writes their projection into cam.
    let navigation: ViewNavigation = set
        .views()
        .iter()
        .map(|view| {
            let mut look = ViewLook::from_ui(&app.ui);
            if matches!(view.kind, ViewKind::Model | ViewKind::Render)
                && let Some(spec) = view.spec
            {
                look.options.perspective = spec.camera.fov > 0.0;
                look.options.up_axis = spec.camera.up;
            }
            (view.id, look)
        })
        .collect();
    if app.session.path.as_deref().is_some_and(|p| same_path(p, path)) {
        app.docs.views = set;
        app.docs.restore_views = false;
        app.docs.inspect.clear();
        app.docs.navigation = navigation;
        let active = app.docs.views.active().clone();
        if let Some(mut look) = app.docs.navigation.remove(&active.id) {
            look.swap(app);
        }
        apply_recalled_view(app, &active);
        // The restored view is the one shown, so it is the focused one too, as when a view is
        // opened by hand ([`change_views`]): a sheet takes clicks only while it is focused.
        if let Err(error) = crate::sketch_view::sync(app) {
            app.set_status(error, true);
        }
        crate::drawing_sheet_page::retire_closed(app);
        return Some(active.kind);
    } else if let Some(slot) = app.docs.slots.iter_mut().flatten().find(|slot| slot.session.path.as_deref().is_some_and(|p| same_path(p, path))) {
        if matches!(set.active().kind, ViewKind::Model | ViewKind::Render)
            && let Some(spec) = set.active().spec
        {
            slot.cam = spec.camera;
        }
        slot.views = set;
        slot.inspect.clear();
        slot.navigation = navigation;
        slot.restore_views = true;
    }
    None
}

/// A design from the file `path` has just finished opening (shown or behind): it gets its
/// remembered views back, and the shown one takes the view the command line asked to start on
/// (`--view`, once).
pub(crate) fn design_opened(app: &mut SolveApp, path: &str) {
    // The view the open put the design shown on because the person asked for it: the one it was
    // closed with, then `--view`.
    let mut asked = None;
    if app.preferences.design_reopen_views {
        let saved = app.docs.view_memory.recall(path);
        asked = restore_views_from(app, path, saved);
    }
    if app.session.path.as_deref().is_some_and(|p| same_path(p, path))
        && let Some(kind) = crate::new_window::take_start_view().and_then(|key| ViewKind::from_key(&key))
    {
        view_open(app, kind, None, true);
        asked = Some(kind);
    }
    // Entering the kind's workspace moves the design off a view other than Model, whether the
    // workspace follows the view or not (leaving Render shows Model in both).
    let placed = asked.is_some_and(|kind| kind != ViewKind::Model);
    // A part, assembly or drawing file starts where its kind does, unless the open has already put
    // the design shown on a view other than Model the person asked for (`--view`, or a restored
    // active view): entering the kind's workspace would move it off that view. A Model view asked
    // for, and a design opened behind another tab (which gets its mode only), still start.
    if !placed {
        crate::file_kind_start::opened(app, path);
    }
    // New Drawing File waits for this design to make its drawing.
    crate::new_linked::after_open(app);
}

/// Close the view `id` of the shown design (never the last one; Reopen brings it back).
pub fn view_close(app: &mut SolveApp, id: u64) -> bool {
    if !app.view_windows.is_child() && app.docs.views.len() == 1 && app.docs.views.get(id).is_some() {
        return false;
    }
    if !crate::sketch_view::before_close(app, &[id]) {
        return false;
    }
    if let Some(closed) = crate::view_windows::close_view(app, id) {
        return closed;
    }
    change_views(app, |views| views.close(id))
}

/// Stop showing the view `id` beside the others; it stays open, reached from the bar.
pub fn view_unshow(app: &mut SolveApp, id: u64) -> bool {
    change_views(app, |views| views.unshow(id))
}

/// Close the other views of the shown design, keeping `id`.
pub fn view_close_others(app: &mut SolveApp, id: u64) {
    let closing: Vec<_> = app.docs.views.views().iter().map(|view| view.id).filter(|other| *other != id).collect();
    if !crate::sketch_view::before_close(app, &closing) {
        return;
    }
    change_views(app, |views| views.close_others(id));
}

/// Close the views after `id` in the shown design.
pub fn view_close_right_of(app: &mut SolveApp, id: u64) {
    let closing: Vec<_> = app.docs.views.views().iter().map(|view| view.id).skip_while(|other| *other != id).skip(1).collect();
    if !crate::sketch_view::before_close(app, &closing) {
        return;
    }
    change_views(app, |views| views.close_right_of(id));
}

/// Show the view `id` of the shown design. False when there is none.
pub fn view_activate(app: &mut SolveApp, id: u64) -> bool {
    crate::view_windows::focus_view(app, id, None).is_ok()
}

pub(crate) fn activate_local_view(app: &mut SolveApp, id: u64) -> bool {
    if app.docs.views.get(id).is_none() {
        return false;
    }
    crate::view_windows::record_local_focus(app, id);
    let follows = app.preferences.workspace_follows_view;
    change_views(app, |views| {
        let previous = views.active().id;
        if follows && views.is_tiled() && !views.tiles().is_some_and(|tiles| tiles.contains(id)) {
            views.place_tile(id, solidcraft_views::Placement::Replace(previous));
        }
        views.activate(id)
    })
}

/// Bring back the view the shown design closed last and show it.
pub fn view_reopen(app: &mut SolveApp) -> Option<u64> {
    change_views(app, ViewSet::reopen)
}

/// Rename the view `id` of the shown design (a name [`ViewSet::rename`] accepts).
pub fn view_rename(app: &mut SolveApp, id: u64, name: &str) -> bool {
    app.docs.views.rename(id, name)
}

/// Start typing a new name for the view `id` of the shown design in its sub-tab, with the name as
/// it is. False when there is no such view.
pub fn view_rename_start(app: &mut SolveApp, id: u64) -> bool {
    let Some(name) = app.docs.views.get(id).map(|view| view.name.clone()) else { return false };
    app.docs.view_rename = Some(ViewRename { view: id, text: name, focused: false, session: app.session.uid });
    true
}

/// Copy the view `id` of the shown design next to it and show the copy.
pub fn view_duplicate(app: &mut SolveApp, id: u64) -> Option<u64> {
    let state = if id == app.docs.views.active().id { Some(app.session.inspect()) } else { app.docs.inspect.get(&id).cloned() };
    let options = app.docs.navigation.get(&id).map(|look| look.options);
    let copy = change_views(app, |views| views.duplicate(id))?;
    if let Some(mut options) = options {
        options.swap(&mut app.ui);
    }
    if let Some(state) = state {
        app.session.set_inspect(state);
        app.docs.inspect.insert(copy, app.session.inspect());
    }
    Some(copy)
}

/// Arrange the available views, adding Model views or leaving picker cells as requested.
pub fn view_layout(app: &mut SolveApp, preset: solidcraft_views::Preset) -> usize {
    if preset == solidcraft_views::Preset::Single {
        app.docs.views.untile();
        return 1;
    }
    if !app.docs.views.active().kind.can_tile() {
        return 1;
    }
    let fill = app.docs.layout_fill;
    if fill == LayoutFill::Picker {
        return app.docs.views.set_layout_padded(preset);
    }
    let shown = app.docs.views.active().clone();
    for n in app.docs.views.layout_view_count()..preset.tiles() {
        let added = match fill {
            LayoutFill::Standard => view_copy_at(app, FILL_ANGLES[n.saturating_sub(1).min(FILL_ANGLES.len() - 1)]),
            _ if shown.kind == ViewKind::Model => view_duplicate(app, shown.id),
            _ => new_model_at(app, None),
        };
        if added.is_none() {
            break;
        }
        change_views(app, |views| views.activate(shown.id));
    }
    change_views(app, |views| views.set_layout(preset))
}

/// The standard views the empty places of a layout get, in turn ([`LayoutFill::Standard`]).
const FILL_ANGLES: [solidcraft_viewport::StandardView; 3] =
    [solidcraft_viewport::StandardView::Front, solidcraft_viewport::StandardView::Right, solidcraft_viewport::StandardView::Top];

/// A new Model view of the shown design looking from `angle`, next to the shown one, which stays
/// the shown one. None when the design has no room for another view.
fn view_copy_at(app: &mut SolveApp, angle: solidcraft_viewport::StandardView) -> Option<u64> {
    if app.docs.views.active().kind != ViewKind::Model {
        return new_model_at(app, Some(angle));
    }
    let shown = app.docs.views.active().id;
    let copy = view_duplicate(app, shown)?;
    // The copy is shown now, its look in the app: turn it, and going back to the first keeps that.
    app.cam.set_view(angle);
    change_views(app, |views| views.activate(shown));
    Some(copy)
}

/// Start a Model view at the saved Model camera when a different workspace is showing.
fn new_model_at(app: &mut SolveApp, angle: Option<solidcraft_viewport::StandardView>) -> Option<u64> {
    if app.docs.views.len() >= solidcraft_views::MAX_VIEWS {
        return None;
    }
    let active = app.docs.views.active().id;
    let mut camera =
        app.docs.views.views().iter().find(|view| view.kind == ViewKind::Model).and_then(|view| view.spec).map_or(app.cam, |spec| spec.camera);
    if let Some(angle) = angle {
        camera.set_view(angle);
    }
    let id = app.docs.views.open(ViewKind::Model, None, false);
    app.docs.views.set_spec(id, solidcraft_viewport::ViewSpec::new(camera));
    app.docs.views.activate(active);
    Some(id)
}

/// Show a new view looking from `angle` in the empty cell number `ordinal` of the layout.
pub fn view_fill_angle(app: &mut SolveApp, ordinal: usize, angle: solidcraft_viewport::StandardView) -> Option<u64> {
    let copy = view_copy_at(app, angle)?;
    change_views(app, |views| views.fill_empty(ordinal, copy)).then_some(copy)
}

/// Show the open view `id` in the empty cell number `ordinal` of the layout.
pub fn view_fill_open(app: &mut SolveApp, ordinal: usize, id: u64) -> bool {
    change_views(app, |views| views.fill_empty(ordinal, id))
}

/// Close the empty cell number `ordinal` of the layout.
pub fn view_close_empty(app: &mut SolveApp, ordinal: usize) -> bool {
    change_views(app, |views| views.remove_empty(ordinal))
}

/// Show an open view beside the active view. With no id, start another Model view.
pub fn view_beside(app: &mut SolveApp, id: Option<u64>, edge: solidcraft_views::Edge) -> Option<u64> {
    let shown = app.docs.views.active().clone();
    if !shown.kind.can_tile() || (app.docs.views.is_tiled() && app.docs.views.tiles().is_some_and(|tiles| tiles.len() >= solidcraft_views::MAX_TILES))
    {
        return None;
    }
    let id = match id {
        Some(id) => id,
        None if shown.kind == ViewKind::Render => new_model_at(app, None)?,
        None => {
            let copy = view_duplicate(app, shown.id)?;
            view_activate(app, shown.id);
            copy
        }
    };
    change_views(app, |views| views.show_beside(id, edge)).then_some(id)
}

/// Move the view at place `from` of the shown design to place `to`.
pub fn view_move(app: &mut SolveApp, from: usize, to: usize) {
    crate::view_windows::remember_strip_order(app);
    app.docs.views.move_view(from, to);
    let window = app.view_windows.current_window();
    crate::view_windows::remember_local_reorder(app, window);
}

/// The views of the design in tab `design` (the strip's order), each with whether it is shown.
/// Empty for a tab that does not exist.
pub fn views_info(app: &SolveApp, design: usize) -> Vec<(DesignView, bool)> {
    views_of(app, design).map(|set| set.views().iter().map(|view| (view.clone(), view.id == set.active().id)).collect()).unwrap_or_default()
}

pub(crate) fn visible_view_ids(app: &SolveApp) -> Vec<u64> {
    let views = &app.docs.views;
    views.tiles().filter(|_| views.is_tiled()).map_or_else(|| vec![views.active().id], solidcraft_views::Tiles::views)
}

/// Copy only the linked components to other visible Model cameras in this window.
pub(crate) fn link_visible_cameras(app: &mut SolveApp, source: u64, camera: Camera, before: Option<Camera>) {
    use solidcraft_views::CameraLinkMode::{Both, Orientation, Zoom};
    if crate::sketch_view::camera_transition(app, source, camera) {
        return;
    }
    let mode = app.docs.views.camera_link();
    let orientation = matches!(mode, Both | Orientation)
        && before.is_none_or(|before| (before.yaw, before.pitch, before.roll) != (camera.yaw, camera.pitch, camera.roll));
    let zoom = matches!(mode, Both | Zoom) && before.is_none_or(|before| (before.half_height() - camera.half_height()).abs() > 1e-9);
    if !(orientation || zoom)
        || !app.docs.views.is_tiled()
        || !camera.is_valid()
        || !app.docs.views.get(source).is_some_and(|view| view.kind == ViewKind::Model)
    {
        return;
    }
    let active = app.docs.views.active().id;
    // The height the source shows, at the angle it is drawn with: each view has its own projection.
    let shown = Camera { fov: drawn_fov(app, source, camera), ..camera }.half_height();
    for id in visible_view_ids(app).into_iter().filter(|id| *id != source) {
        let Some(view) = app.docs.views.get(id).filter(|view| view.kind == ViewKind::Model) else { continue };
        let mut to = if id == active { app.cam } else { view.spec.map_or(app.cam, |spec| spec.camera) };
        if orientation {
            (to.yaw, to.pitch, to.roll) = (camera.yaw, camera.pitch, camera.roll);
        }
        if zoom {
            let drawn = Camera { fov: drawn_fov(app, id, to), ..to };
            let scale = drawn.half_height() / drawn.distance;
            // No distance bound of its own: the source's distance already keeps the zoom's
            // (`Camera::zoom_at`), and a Fit can leave it past 1e7 on a model kilometres across.
            let distance = shown / scale;
            if distance.is_finite() && distance > 0.0 {
                to.distance = distance;
            }
        }
        if id == active {
            app.cam = to;
            app.cam_anim = None;
            app.pending_fit = None;
        } else if let Some(look) = app.docs.navigation.get_mut(&id) {
            look.motion.cam_anim = None;
            look.motion.pending_fit = None;
        }
        app.docs.views.set_spec(id, solidcraft_viewport::ViewSpec::new(to));
    }
}

/// The angle view `id` draws `camera` with: its own projection options, not the camera's stored
/// angle (0 unless a saved view set one).
fn drawn_fov(app: &mut SolveApp, id: u64, camera: Camera) -> f64 {
    with_view_look(app, id, |app| {
        let own = std::mem::replace(&mut app.cam, camera);
        let fov = app.view_fov();
        app.cam = own;
        fov
    })
}

pub(crate) fn align_linked_cameras(app: &mut SolveApp) {
    let view = app.docs.views.active();
    let source = if view.kind == ViewKind::Model {
        Some((view.id, app.cam))
    } else {
        visible_view_ids(app).into_iter().find_map(|id| {
            let view = app.docs.views.get(id)?;
            (view.kind == ViewKind::Model).then(|| (id, view.spec.map_or(app.cam, |spec| spec.camera)))
        })
    };
    if let Some((id, camera)) = source {
        link_visible_cameras(app, id, camera, None);
    }
}

pub(crate) fn sync_linked_active(app: &mut SolveApp) {
    let view = app.docs.views.active();
    if view.kind != ViewKind::Model || !app.docs.views.is_tiled() || app.docs.views.camera_link() == solidcraft_views::CameraLinkMode::Off {
        return;
    }
    let id = view.id;
    let before = view.spec.map(|spec| spec.camera);
    link_visible_cameras(app, id, app.cam, before);
    app.docs.views.set_spec(id, solidcraft_viewport::ViewSpec::new(app.cam));
}

/// How many views each design has, in tab order (the count badge of a tab with more than one).
pub fn view_counts(app: &SolveApp) -> Vec<usize> {
    (0..app.docs.count()).map(|design| views_of(app, design).map_or(1, ViewSet::len)).collect()
}

/// Whether the sub-tabs of the design in tab `design` are folded into its tab. False for a tab
/// that does not exist.
pub fn views_collapsed(app: &SolveApp, design: usize) -> bool {
    views_of(app, design).is_some_and(ViewSet::collapsed)
}

/// Fold the shown design's sub-tabs into its tab (`collapsed`: its name and how many views it
/// has, with a chevron that shows them again), or show them. The views are unchanged.
pub fn view_collapse(app: &mut SolveApp, collapsed: bool) {
    app.docs.views.set_collapsed(collapsed);
}

fn views_of(app: &SolveApp, design: usize) -> Option<&ViewSet> {
    if design == app.docs.active { Some(&app.docs.views) } else { app.docs.slots.get(design)?.as_ref().map(|slot| &slot.views) }
}

/// The window's device was replaced (`SolveApp::device_replaced`): every view of the shown design,
/// the one on screen and the tiles beside it, builds and uploads its scenes again. Other designs'
/// views upload again when shown (`switch_to`).
pub(crate) fn forget_view_uploads(app: &mut SolveApp) {
    app.viewport.invalidate_view_uploads();
    for look in app.docs.navigation.values_mut() {
        look.scenes = Default::default();
    }
}

/// Live root-window slots across all designs. Closed views retain their camera/navigation,
/// but their consumed upload slots must be fresh before Reopen can draw them again.
pub(crate) fn live_view_picture_slots(app: &mut SolveApp) -> Vec<u64> {
    fn collect(views: &ViewSet, navigation: &mut ViewNavigation, slots: &mut Vec<u64>) {
        slots.extend(views.views().iter().map(|view| view.id));
        for (id, look) in navigation {
            if views.window_of(*id).is_none() {
                look.scenes.retire_uploads();
            }
        }
    }
    let mut slots = vec![0];
    if let Some(preview) = &app.docs.selection_preview {
        slots.push(preview.slot);
    }
    collect(&app.docs.views, &mut app.docs.navigation, &mut slots);
    for slot in app.docs.slots.iter_mut().flatten() {
        collect(&slot.views, &mut slot.navigation, &mut slots);
    }
    slots.sort_unstable();
    slots.dedup();
    slots
}

/// Exact native ownership after every temporary child/document swap has ended.
pub(crate) fn view_picture_window_owners(app: &SolveApp) -> std::collections::HashMap<(u64, solidcraft_views::WindowId), Vec<u64>> {
    let mut owners = std::collections::HashMap::new();
    let mut add = |tab: u64, views: &ViewSet| {
        for window in views.windows() {
            owners.insert((tab, window.id), window.views.views().iter().map(|view| view.id).collect());
        }
    };
    add(app.docs.current_tab(), &app.docs.views);
    for slot in app.docs.slots.iter().flatten() {
        add(slot.tab, &slot.views);
    }
    owners
}

/// Carry out a checked `tab.view.*` command (`v`: the engine's echo of its parameters) on the
/// shown design, and return the reply with what was done filled in: the engine holds no views.
pub(crate) fn view_command(app: &mut SolveApp, command: &str, v: Value) -> Result<Value, String> {
    if matches!(
        command,
        "tab.view.layout"
            | "tab.view.beside"
            | "tab.view.open"
            | "tab.view.equal_sizes"
            | "tab.view.link"
            | "tab.view.reset_cameras"
            | "tab.view.close_others"
            | "tab.view.close_right"
    ) {
        let requested = v.get("window").and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok()).or_else(|| {
            if matches!(command, "tab.view.close_others" | "tab.view.close_right") {
                v.get("id")
                    .and_then(Value::as_u64)
                    .and_then(|id| app.docs.views.window_of(id).map(|window| if window == 0 { app.view_windows.current_window() } else { window }))
            } else {
                None
            }
        });
        return crate::view_windows::with_strip(app, requested, |app| view_command_local(app, command, v));
    }
    view_command_local(app, command, v)
}

pub(crate) fn set_compass(app: &mut SolveApp, request: Value) -> Result<Value, String> {
    let options: solidcraft_engine::schema::tab_views::ViewCompassParams =
        serde_json::from_value(request.clone()).map_err(|error| error.to_string())?;
    if !app.docs.views.set_compass(options.view, options.on) {
        return Err("no_such_3d_view".into());
    }
    Ok(request)
}

fn view_command_local(app: &mut SolveApp, command: &str, mut v: Value) -> Result<Value, String> {
    let active = app.docs.views.active().id;
    let asked = v.get("id").and_then(Value::as_u64).unwrap_or(active);
    let place = |key: &str| v.get(key).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    let id = match command {
        "tab.view.preview_selection" => {
            let request: solidcraft_engine::schema::tab_views::TabViewPreviewParams =
                serde_json::from_value(v.clone()).map_err(|error| error.to_string())?;
            app.docs.selection_preview = request.bodies.map(|names| crate::view_tiles::SelectionPreview::new(app, &names)).transpose()?;
            return Ok(v);
        }
        "tab.view.open" => {
            let kind = v.get("kind").and_then(Value::as_str).and_then(ViewKind::from_key).unwrap_or(app.docs.views.active().kind);
            let mut subject = v.get("subject").and_then(Value::as_str).map(str::to_owned);
            if kind == ViewKind::Sheet {
                let (drawing, sheet) = crate::sheet_views::resolve(app, subject.as_deref())?;
                subject = Some(crate::sheet_views::subject(drawing, sheet));
                v["subject"] = json!(subject);
            }
            let reuse = v.get("reuse").and_then(Value::as_bool).unwrap_or(false);
            if kind == ViewKind::Sheet
                && (app.preferences.workspace_follows_view || app.preferences.design_sub_tab_sheets)
                && !(reuse
                    && app.preferences.design_reuse_views
                    && app.docs.views.views().iter().any(|view| view.kind == kind && view.subject == subject))
                && crate::view_windows::layout_views(app).len() >= solidcraft_views::MAX_VIEWS
            {
                return Err(tr!(app, "sheet_views.limit").to_owned());
            }
            Some(view_open(app, kind, subject, reuse))
        }
        "tab.view.close" => {
            if app.docs.views.window_of(asked).is_none() {
                return Err(format!("there is no view {asked}"));
            }
            if !view_close(app, asked) {
                return Err("the last view of a design stays open".into());
            }
            Some(asked)
        }
        "tab.view.close_others" | "tab.view.close_right" => {
            if app.docs.views.get(asked).is_none() {
                return Err(format!("there is no view {asked} in this window"));
            }
            if command == "tab.view.close_others" {
                view_close_others(app, asked);
            } else {
                view_close_right_of(app, asked);
            }
            v["window"] = json!(app.view_windows.current_window());
            Some(asked)
        }
        "tab.view.reopen" => Some(view_reopen(app).ok_or("there is no closed view to reopen")?),
        "tab.view.activate" => {
            let window = v.get("window").and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok());
            let id = match place("index") {
                Some(index) => crate::view_windows::view_at(app, window, index)?,
                None => asked,
            };
            crate::view_windows::focus_view(app, id, window)?;
            Some(id)
        }
        "tab.view.rename" => {
            match v.get("name").and_then(Value::as_str) {
                // No name: the window types it in the view's own sub-tab.
                None if view_rename_start(app, asked) => {}
                Some(name) if view_rename(app, asked, name) => {}
                _ => return Err(format!("there is no view {asked}, or its name is not acceptable")),
            }
            Some(asked)
        }
        "tab.view.duplicate" => Some(view_duplicate(app, asked).ok_or("there is no such view, or the design has too many views")?),
        "tab.view.layout" => {
            let preset = v.get("layout").and_then(Value::as_str).and_then(solidcraft_views::Preset::from_key).ok_or("unknown layout")?;
            let shown = view_layout(app, preset);
            align_linked_cameras(app);
            v["shown"] = json!(shown);
            None
        }
        "tab.view.equal_sizes" => {
            app.docs.views.equal_sizes();
            v["shown"] = json!(visible_view_ids(app).len());
            None
        }
        "tab.view.link" => {
            let params = serde_json::from_value::<solidcraft_engine::schema::tab_views::TabViewLinkParams>(v).map_err(|error| error.to_string())?;
            app.docs.views.set_camera_link(params.mode.into());
            align_linked_cameras(app);
            return serde_json::to_value(params).map_err(|error| error.to_string());
        }
        "tab.view.reset_cameras" => {
            crate::view_tiles::reset_cameras(app);
            v["shown"] = json!(visible_view_ids(app).len());
            None
        }
        "tab.view.beside" => {
            // A view that is in no window is missing, whatever else is asked of it. One in another
            // window is not missing: it is refused below as it always was, for this strip's layout.
            if v.get("id").and_then(Value::as_u64).is_some_and(|id| app.docs.views.get(id).is_none() && app.docs.views.window_of(id).is_none()) {
                return Err("no_such_view".into());
            }
            let id = if let Some(placement) = v.get("placement") {
                let placement = serde_json::from_value::<solidcraft_engine::schema::tab_views::TabViewPlacement>(placement.clone())
                    .map_err(|error| error.to_string())?;
                if !change_views(app, |views| views.place_tile(asked, placement.into())) {
                    return Err("the requested view cannot be placed in that cell".into());
                }
                asked
            } else {
                let edge = match v.get("edge").and_then(Value::as_str) {
                    Some("left") => solidcraft_views::Edge::Left,
                    Some("top") => solidcraft_views::Edge::Top,
                    Some("bottom") => solidcraft_views::Edge::Bottom,
                    _ => solidcraft_views::Edge::Right,
                };
                let asked = v.get("id").and_then(Value::as_u64);
                view_beside(app, asked, edge).ok_or_else(|| tr!(app, "sheet_views.cannot_tile").to_owned())?
            };
            v["shown"] = json!(app.docs.views.tiles().map_or(1, solidcraft_views::Tiles::len));
            Some(id)
        }
        "tab.view.move_to_window" => {
            let view = v.get("view").and_then(Value::as_u64).ok_or("no_such_view")?;
            return crate::view_windows::detach(app, view, &v);
        }
        "tab.view.pop_out" => {
            crate::view_windows::detach(app, asked, &v)?;
            Some(asked)
        }
        "tab.view.collapse" => {
            let collapsed = v.get("collapsed").and_then(Value::as_bool).unwrap_or(!app.docs.views.collapsed());
            view_collapse(app, collapsed);
            None
        }
        "tab.view.move" => {
            let len = app.docs.views.len();
            let (from, to) = (place("from").filter(|n| *n < len), place("to").filter(|n| *n < len));
            let (Some(from), Some(to)) = (from, to) else { return Err(format!("places are 0 to {}", len - 1)) };
            view_move(app, from, to);
            None
        }
        _ => None,
    };
    sync_views(app);
    if let Some(reply) = v.as_object_mut() {
        if let Some(id) = id {
            reply.insert("id".into(), json!(id));
        }
        if matches!(command, "tab.view.collapse" | "tab.view.list") {
            reply.insert("collapsed".into(), json!(app.docs.views.collapsed()));
        }
        if command == "tab.view.list" {
            let list = views_info(app, app.docs.active)
                .into_iter()
                .map(|(view, active)| json!({"id": view.id, "kind": view.kind.key(), "name": view.name, "subject": view.subject, "active": active}));
            reply.insert("views".into(), Value::Array(list.collect()));
        }
    }
    Ok(v)
}

/// The open design saved at `path`, shown or in the background.
pub(crate) fn session_at<'a>(app: &'a SolveApp, path: &str) -> Option<&'a Session> {
    let saved_at = |s: &Session| s.path.as_deref().is_some_and(|p| same_path(p, path));
    if saved_at(&app.session) {
        return Some(&app.session);
    }
    app.docs.slots.iter().flatten().map(|s| &s.session).find(|s| saved_at(s))
}

/// Every edit in place: of the tab shown, and of the tabs in the background.
pub(crate) fn edits_mut(app: &mut SolveApp) -> Vec<&mut crate::edit_in_place::PartContext> {
    let mut edits: Vec<_> = app.docs.slots.iter_mut().flatten().filter_map(|s| s.edit_in_place.as_mut()).collect();
    edits.extend(app.edit_in_place.active.as_mut());
    edits
}

/// The active edit in place for the open design saved at `path`, shown or in the background.
pub(crate) fn edit_at<'a>(app: &'a SolveApp, path: &str) -> Option<&'a crate::edit_in_place::PartContext> {
    if app.session.path.as_deref().is_some_and(|p| same_path(p, path)) {
        return app.edit_in_place.active.as_ref();
    }
    app.docs.slots.iter().flatten().find(|s| s.session.path.as_deref().is_some_and(|p| same_path(p, path))).and_then(|s| s.edit_in_place.as_ref())
}

/// [`edit_at`], to update it.
pub(crate) fn edit_at_mut<'a>(app: &'a mut SolveApp, path: &str) -> Option<&'a mut crate::edit_in_place::PartContext> {
    if app.session.path.as_deref().is_some_and(|p| same_path(p, path)) {
        return app.edit_in_place.active.as_mut();
    }
    app.docs.slots.iter_mut().flatten().find(|s| s.session.path.as_deref().is_some_and(|p| same_path(p, path))).and_then(|s| s.edit_in_place.as_mut())
}

/// Whether the open design saved at `path` has an open dialog, sketch, tool, pending edit or background job.
pub(crate) fn slot_busy_at(app: &SolveApp, path: &str) -> bool {
    if app.session.path.as_deref().is_some_and(|p| same_path(p, path)) {
        return app.dialog.is_some()
            || app.cable_route.is_some()
            || app.applying.is_some()
            || app.editing_state.is_some()
            || app.pending_feature_edit.is_some()
            || app.tool.is_some()
            || app.session.active_sketch.is_some()
            || app.params.is_some()
            || app.design_properties.is_some()
            || app.deferred.is_some()
            || !app.deferred_queue.is_empty()
            || app.delete_check.is_some();
    }
    app.docs.slots.iter().flatten().find(|s| s.session.path.as_deref().is_some_and(|p| same_path(p, path))).is_some_and(|slot| {
        slot.session.active_sketch.is_some()
            || slot.pending_feature_edit.is_some()
            || slot.work.dialog.is_some()
            || slot.work.cable_route.is_some()
            || slot.work.editing_state.is_some()
            || slot.work.tool.is_some()
            || slot.work.params.is_some()
            || slot.work.design_properties.is_some()
            || slot.jobs.is_busy()
    })
}

/// The open design saved at `path` read every link again without an error, from the files as
/// `stamps` found them: its record of them (`Documents::link_stamps`, or its tab's) is now that.
pub(crate) fn record_stamps_at(app: &mut SolveApp, path: &str, stamps: &[(u64, crate::linked_source::Stamp)]) {
    let record = if app.session.path.as_deref().is_some_and(|p| same_path(p, path)) {
        &mut app.docs.link_stamps
    } else {
        let saved_at = |s: &DocSlot| s.session.path.as_deref().is_some_and(|p| same_path(p, path));
        let Some(slot) = app.docs.slots.iter_mut().flatten().find(|s| saved_at(s)) else {
            return;
        };
        &mut slot.link_stamps
    };
    for (c, s) in stamps {
        crate::linked_source::record(record, *c, *s);
    }
}

/// [`session_at`], to change it.
pub(crate) fn session_at_mut<'a>(app: &'a mut SolveApp, path: &str) -> Option<&'a mut Session> {
    let saved_at = |s: &Session| s.path.as_deref().is_some_and(|p| same_path(p, path));
    if saved_at(&app.session) {
        return Some(&mut app.session);
    }
    app.docs.slots.iter_mut().flatten().map(|s| &mut s.session).find(|s| saved_at(s))
}

/// The design `uid` behind another tab.
pub(crate) fn session_behind_mut(app: &mut SolveApp, uid: u64) -> Option<&mut Session> {
    app.docs.slots.iter_mut().flatten().map(|s| &mut s.session).find(|s| s.uid == uid)
}

/// The background `DocSlot` saved at `path` (if open in a non-active tab).
pub(crate) fn slot_for_path<'a>(app: &'a SolveApp, path: &str) -> Option<&'a DocSlot> {
    app.docs.slots.iter().flatten().find(|s| s.session.path.as_deref().is_some_and(|p| same_path(p, path)))
}

/// Target tab resolved from a control request's optional `document` selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestTab {
    /// No `document` selector given, matched the active tab, or a global window/open/list request.
    Active,
    /// Matched a parked background `DocSlot` (`slot.tab`).
    Background(u64),
}

/// Remove the optional `document` tab selector before handing `params` to the engine or UI
/// handlers. `assistant.*` methods parse their own `document` selector directly.
pub(crate) fn strip_document_param(method: &str, params: &mut Value) {
    if method.starts_with("assistant.") {
        return;
    }
    if let Some(o) = params.as_object_mut() {
        o.remove("document");
    }
}

/// [`strip_document_param`] of a request for the design `session`: one that named it keeps its id, for
/// when it has to wait. By then another design may be in front, or have the title or path it gave.
pub(crate) fn keep_named_design(session: &Session, req: &mut crate::control::ControlRequest) {
    if req.params.get("document").is_some_and(|d| !d.is_null()) {
        req.design = Some(session.document_id.clone());
    }
    strip_document_param(&req.method, &mut req.params);
}

fn is_global_control_command(req: &crate::control::ControlRequest) -> Option<&'static str> {
    if !matches!(req.method.as_str(), "engine.execute" | "command") {
        return None;
    }
    let cmd = req.params.get("command").or_else(|| req.params.get("id")).and_then(Value::as_str)?;
    solidcraft_engine::find_command(cmd).map(|s| s.id)
}

fn method_requires_foreground_tab(req: &crate::control::ControlRequest) -> bool {
    if req.method.starts_with("assistant.") || req.method.starts_with("control.") {
        return true;
    }
    if matches!(
        req.method.as_str(),
        "ui.screenshot"
            | "ui.file"
            | "ui.home"
            | "ui.prefs"
            | "ui.window"
            | "ui.click"
            | "ui.move"
            | "ui.drag"
            | "ui.scroll"
            | "ui.key"
            | "ui.text"
            | "ui.menu"
            | "ui.menuPick"
            | "ui.rename"
            | "ui.confirm"
            | "ui.shortcut"
            | "ui.capture"
            | "ui.set"
            | "ui.inspect"
            | "ui.selection"
            | "ui.sketchToScreen"
            | "ui.editFeature"
            | "ui.start"
            | "ui.documents"
            | "ui.panel_fixture"
            | "ui.icon_audit"
            | "document.import"
    ) {
        return true;
    }
    false
}

fn is_true(params: Option<&Value>, key: &str) -> bool {
    params.and_then(|p| p.get(key)).and_then(Value::as_bool) == Some(true)
}

/// The command `id` with `params` when it puts another design in the place of the one it runs on. A
/// control request for one keeps unsaved changes there: see [`run_beside`].
pub(crate) fn replaces_design(id: &str, params: Option<&Value>) -> Option<&'static str> {
    let id = solidcraft_engine::find_command(id)?.id;
    matches!(id, "file.new" | "doc.recover").then_some(id).filter(|id| *id != "file.new" || !is_true(params, "new_tab"))
}

/// [`replaces_design`] where the design in front has changes to keep.
pub(crate) fn replaces_unsaved(app: &SolveApp, id: &str, params: Option<&Value>) -> Option<&'static str> {
    replaces_design(id, params).filter(|_| shown_unsaved(app))
}

/// Whether a page that embeds the app shows its designs: it has no tabs, so nobody would see a
/// design kept in another one.
fn has_no_tabs(app: &SolveApp) -> bool {
    app.embedded || app.embed_editor
}

/// The design in front, as a reply names the one left open: its id, and its name as its tab shows it.
fn left_open(app: &SolveApp) -> Value {
    json!({"document_id": app.session.document_id, "name": tab_name(app, &app.session)})
}

/// What a control request did instead of dropping the unsaved changes of the design in front: the
/// tab it opened, and the one it left as it was.
pub(crate) struct Beside {
    opened: u64,
    left: u64,
    /// The design left open, for the reply ([`left_open`]).
    kept: Value,
    /// The checkpoint a batch holds in the tab opened for it: a recovery copy its steps discard goes
    /// once the tab stays open, not when the batch is taken back.
    held: Option<u64>,
}

impl Beside {
    /// Say in `reply` which design was left open, and the id of the one started.
    pub(crate) fn tell(&self, document_id: &str, reply: &mut Value) {
        if let Some(o) = reply.as_object_mut() {
            o.entry("document_id").or_insert_with(|| json!(document_id));
            o.insert("kept_open".into(), self.kept.clone());
        }
    }

    /// Hold a checkpoint in the tab opened, until [`Beside::stays`] or the tab closes.
    pub(crate) fn hold(&mut self, app: &mut SolveApp) {
        self.held = Some(app.session.held_checkpoint());
    }

    /// The design in the tab opened, shown or behind another one.
    fn session<'a>(&self, app: &'a mut SolveApp) -> Option<&'a mut Session> {
        if app.docs.current_tab() == self.opened {
            return Some(&mut app.session);
        }
        app.docs.slot_for_tab_mut(self.opened).map(|slot| &mut slot.session)
    }

    /// The tab stays open, but its batch did not end well: a recovery copy it discarded is kept.
    pub(crate) fn stays_unfinished(&self, app: &mut SolveApp) {
        if let Some((held, session)) = self.held.zip(self.session(app)) {
            session.dry_checkpoint(held);
            session.drop_checkpoint(held);
        }
    }

    /// [`Beside::tell`] for a batch whose tab stays open: what it recovered needs its copy no more.
    pub(crate) fn stays(&self, app: &mut SolveApp, document_id: &str, reply: &mut Value) {
        self.tell(document_id, reply);
        let Some((held, session)) = self.held.zip(self.session(app)) else { return };
        let kept = session.drop_checkpoint(held);
        if !kept.is_empty() {
            reply["recovery_kept"] = json!(kept);
        }
    }

    /// Nothing is to stay of what ran in the new tab: it closes, and the design left open is shown
    /// again where the new one was.
    pub(crate) fn take_back(&self, app: &mut SolveApp) {
        let Some(at) = app.docs.tab_index(self.opened) else { return };
        if at == app.docs.active
            && let Some(left) = app.docs.tab_index(self.left)
        {
            crate::agent_chat::follow_new_tab(app, |app| switch(app, left));
        }
        if let Some(at) = app.docs.tab_index(self.opened) {
            close_opened(app, at);
        }
    }
}

/// Why the design in front can't stay open beside another one, where a page embeds the app.
fn no_tab_to_keep(app: &SolveApp, command: &str) -> Option<String> {
    has_no_tabs(app).then(|| {
        format!(
            "{} `{command}` would drop the unsaved changes of the open design, and this window has no tabs to keep it in; save it first, or \
             close it with document.close and `discard: true`",
            solidcraft_control::NOT_RUN
        )
    })
}

/// Why no other design fits beside the one in front, which has unsaved changes, and what to do.
fn room_beside(app: &SolveApp) -> Result<(), String> {
    if app.docs.count() < MAX_OPEN {
        return Ok(());
    }
    Err(format!(
        "{} at most {MAX_OPEN} designs can be open, and the one in front has unsaved changes; save it, or close a design with document.close \
         and `discard: true`, then send this again",
        solidcraft_control::NOT_RUN
    ))
}

/// Run `id`, which [`replaces_unsaved`] work, in a tab of its own, so that the design in front stays
/// open as it is. Nothing asks: the reply names the design left open (`kept_open`).
pub(crate) fn run_beside(app: &mut SolveApp, id: &str, mut params: Value) -> Result<Value, String> {
    if let Some(why) = no_tab_to_keep(app, id) {
        return Err(why);
    }
    room_beside(app)?;
    // Asked for the same tab: it goes to one of its own.
    take_new_tab(&mut params);
    // Checked at the level of the design left open: the new tab's design has its own.
    let warnings = crate::control::contract_check_before_run(id, &params, app.session.param_check)?;
    let beside = Beside { opened: 0, left: 0, kept: left_open(app), held: None };
    let mut reply = run_in_new_tab(app, id, params)?;
    beside.tell(&app.session.document_id, &mut reply);
    if !warnings.is_empty() {
        reply["param_warnings"] = json!(warnings);
    }
    Ok(reply)
}

/// An empty design in a tab of its own, for a batch or script whose first step `id`
/// [`replaces_unsaved`] work: all its steps then run there. Not for an assistant that opens its tabs
/// behind the one shown: its steps would run on the design in front.
pub(crate) fn open_beside(app: &mut SolveApp, id: &str) -> Result<Beside, String> {
    if let Some(why) = no_tab_to_keep(app, id) {
        return Err(why);
    }
    let from_assistant = crate::agent_chat::dispatching_turn(app).is_some() || app.agent_chat.following_document;
    if from_assistant && !app.preferences.agent_follow_opened_tabs {
        return Err(format!(
            "{} the design in front has unsaved changes, and these steps would run there; send `{id}` on its own first, then the other steps",
            solidcraft_control::NOT_RUN
        ));
    }
    room_beside(app)?;
    check_cable_switch(app)?;
    let left = tab_id_mut(app, app.docs.active);
    let kept = left_open(app);
    let level = app.session.param_check;
    open_tab(app, Session::new_design("Untitled"))?;
    crate::prefs::apply_new_design(app);
    app.session.param_check = level;
    Ok(Beside { opened: tab_id_mut(app, app.docs.active), left, kept, held: None })
}

/// Why step `id` of a batch or script, or a line of the command search, is not run: it can't change
/// tabs, and without one it [`replaces_unsaved`] work.
pub(crate) fn keeps_unsaved(app: &SolveApp, id: &str) -> String {
    format!(
        "{} `{id}` would drop the unsaved changes of the design in front, `{}` ({}); send it on its own, or as the first step of a batch, and \
         it opens beside that design",
        solidcraft_control::NOT_RUN,
        tab_name(app, &app.session),
        app.session.document_id
    )
}

/// The command `id` with `params` when it drops the unsaved changes of the design it runs on.
fn drops_changes(id: &str, params: Option<&Value>) -> Option<&'static str> {
    let id = solidcraft_engine::find_command(id)?.id;
    let drops = match id {
        "file.revert_saved" => true,
        "document.close" => is_true(params, "discard") && params.and_then(|p| p.get("document_id")).is_none_or(Value::is_null),
        _ => false,
    };
    drops.then_some(id)
}

/// [`drops_changes`] for a command started as a button does (`ui.start`, a result of the command
/// search): one with no dialog runs.
fn start_drops_changes(id: &str) -> Option<&'static str> {
    drops_changes(id, None)
}

/// Why a `ui.intent` is not run, whichever design it names: a line it runs in the command search
/// [`replaces_unsaved`] work. A result picked there runs as its button does: New Design opens a tab.
pub(crate) fn intent_replaces_unsaved(app: &SolveApp, p: &Value) -> Option<String> {
    let steps = app.intent_commands(p);
    let id = steps.iter().filter(|step| step.get("unread").is_some_and(Value::is_boolean)).find_map(|step| {
        let id = step.get("command")?.as_str()?;
        replaces_unsaved(app, id, step.get("params"))
    })?;
    Some(keeps_unsaved(app, id))
}

/// The command a `ui.intent` runs from the command search that drops the unsaved changes of the
/// design in front. A typed line runs with its parameters; one that can't be read yet (`unread`)
/// counts with its worst.
fn intent_drops_changes(app: &SolveApp, p: &Value) -> Option<&'static str> {
    app.intent_commands(p).iter().find_map(|step| {
        let id = step.get("command")?.as_str()?;
        match step.get("unread").and_then(Value::as_bool) {
            Some(true) => drops_changes(id, Some(&json!({"discard": true}))),
            Some(false) => drops_changes(id, step.get("params")),
            None => start_drops_changes(id),
        }
    })
}

/// Why `req`, which names no design, is not run: it would drop the unsaved changes of the design
/// in front, and with several designs open its sender may mean another one. The person can turn to
/// another tab at any time, so being in front does not say which design is meant. An Assistant turn
/// with a tab of its own runs there, not here. With one design open there is no other one to mean.
fn unnamed_loss(app: &SolveApp, req: &crate::control::ControlRequest) -> Option<String> {
    if app.docs.slots.len() < 2 || !shown_unsaved(app) || (req.chat_turn.is_some() && !app.preferences.agent_shared_session) {
        return None;
    }
    let p = &req.params;
    let of =
        |step: &Value| step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).and_then(|id| drops_changes(id, step.get("params")));
    // As `document.list` names it.
    let front = format!("`{}` ({})", tab_name(app, &app.session), app.session.document_id);
    let command = match req.method.as_str() {
        "engine.execute" | "command" => of(p)?,
        "ui.start" => start_drops_changes(p["command"].as_str()?)?,
        "document.close" => drops_changes("document.close", Some(p))?,
        // Its design takes the place of the one in front, where there is no tab to keep that in.
        "document.import" if has_no_tabs(app) => "document.import",
        "ui.intent" => intent_drops_changes(app, p)?,
        // [`control`] reads an `index` that is no whole number as the tab in front.
        "ui.documents" if p["action"] == "close" && is_true(Some(p), "force") && p["index"].as_u64().is_none() => {
            return Some(format!(
                "{} the design in front, {front}, has unsaved changes and several designs are open; pass `index`, a whole number, to say which \
                 one to close",
                solidcraft_control::NOT_RUN
            ));
        }
        // With `discard` too: a script has no dry run, and a batch with such a step runs on the
        // design itself, which only its sender puts back.
        "engine.batch" | "engine.script" => {
            let steps = p.as_array().or_else(|| p.get("commands").and_then(Value::as_array))?;
            // Refused with an answer of its own: the client sends the steps one by one.
            if req.method == "engine.batch" && crate::control::batch_refusal(steps).is_some() {
                return None;
            }
            steps.iter().find_map(of)?
        }
        _ => return None,
    };
    Some(format!(
        "{} `{command}` would drop the unsaved changes of the design in front, {front}, and several designs are open; name the design it is \
         for in `document` (document.list names the open designs)",
        solidcraft_control::NOT_RUN
    ))
}

/// Resolve optional `document` selector (`document_id`, `tab_id`, file path, or title) on `req`
/// within the caller's path scope, without switching the active tab.
pub(crate) fn resolve_request_tab(app: &SolveApp, req: &crate::control::ControlRequest) -> Result<RequestTab, String> {
    // The id kept for a request that waited is only ever an id, not another design's title.
    let kept = req.design.as_ref().map(|id| Value::String(id.clone()));
    let Some(selector) = req.params.get("document").filter(|v| !v.is_null()).or(kept.as_ref()) else {
        return unnamed_loss(app, req).map_or(Ok(RequestTab::Active), Err);
    };
    if let Some(cmd) = is_global_control_command(req)
        && (matches!(cmd, "document.list" | "document.activate" | "doc.open" | "file.import" | "view.next_tab" | "view.previous_tab")
            // A new design in a tab of its own replaces none.
            || (cmd == "file.new" && is_true(req.params.get("params"), "new_tab")))
    {
        return Ok(RequestTab::Active);
    }
    if req.method.starts_with("assistant.") {
        return Ok(RequestTab::Active);
    }
    let (id_or_title, num_tab) = match selector {
        Value::String(s) if !s.trim().is_empty() => (Some(s.trim()), s.trim().parse::<u64>().ok()),
        Value::Number(n) => (None, n.as_u64()),
        _ => return Err("`document` must be a non-empty string (document_id, path, or title) or tab id".into()),
    };
    let scope = crate::control::request_scope(app, &req.params)?;
    solidcraft_engine::io::vfs::scoped(scope, || {
        let sessions = open_sessions(app);
        let tab_of = |i: usize| -> u64 {
            if i == app.docs.active { app.docs.current_tab() } else { app.docs.slots.get(i).and_then(Option::as_ref).map_or(0, |slot| slot.tab) }
        };
        let matched = if let Some(id) = req.design.as_deref().filter(|_| kept.as_ref() == Some(selector)) {
            sessions.iter().position(|s| s.document_id == id)
        } else if let Some(key) = id_or_title {
            sessions
                .iter()
                .position(|s| s.document_id == key)
                .or_else(|| num_tab.and_then(|t| (t != 0).then(|| (0..sessions.len()).find(|&i| tab_of(i) == t)).flatten()))
                .or_else(|| {
                    (solidcraft_engine::io::vfs::check(key).is_ok())
                        .then(|| sessions.iter().position(|s| s.path.as_deref().is_some_and(|p| same_path(p, key))))
                        .flatten()
                })
                .or_else(|| {
                    let hits: Vec<usize> = (0..sessions.len()).filter(|&i| tab_name(app, sessions[i]) == key).collect();
                    if hits.len() > 1 { None } else { hits.into_iter().next() }
                })
        } else if let Some(t) = num_tab.filter(|&t| t != 0) {
            (0..sessions.len()).find(|&i| tab_of(i) == t)
        } else {
            None
        };
        if matched.is_none()
            && let Some(key) = id_or_title
            && (0..sessions.len()).filter(|&i| tab_name(app, sessions[i]) == key).count() > 1
        {
            return Err(format!("`document` \"{key}\" matches more than one open tab; pass document_id or file path"));
        }
        let Some(index) = matched else {
            if let Some(id) = req.design.as_deref().filter(|_| kept.as_ref() == Some(selector)) {
                return Err(format!(
                    "no open design matches `document`: {id} was closed or replaced while the request waited; nothing was applied (document.list \
                     names the open designs)"
                ));
            }
            return Err("no open design matches `document` (document.list names the open designs)".into());
        };
        if let Some(path) = sessions[index].path.as_deref()
            && solidcraft_engine::io::vfs::check(path).is_err()
        {
            return Err("that design is outside the folders this caller may use".into());
        }
        if index == app.docs.active {
            return Ok(RequestTab::Active);
        }
        if method_requires_foreground_tab(req) {
            return Err(format!("`{}` requires the targeted design tab to be active", req.method));
        }
        Ok(RequestTab::Background(tab_of(index)))
    })
}

/// Whether two open tab sessions/contexts directly reference each other via linked components or
/// active Edit in Place.
fn tabs_directly_linked(
    a_sess: &Session,
    a_eip: Option<&crate::edit_in_place::PartContext>,
    b_sess: &Session,
    b_eip: Option<&crate::edit_in_place::PartContext>,
) -> bool {
    let a_uses_b = b_sess.path.as_deref().is_some_and(|p| solidcraft_engine::session_uses_file(a_sess, p));
    let b_uses_a = a_sess.path.as_deref().is_some_and(|p| solidcraft_engine::session_uses_file(b_sess, p));
    let eip_links = |ctx: &crate::edit_in_place::PartContext, other: &Session| {
        other.path.as_deref().is_some_and(|p| same_path(&ctx.assembly, p) || same_path(&ctx.part, p))
    };
    a_uses_b || b_uses_a || a_eip.is_some_and(|c| eip_links(c, b_sess)) || b_eip.is_some_and(|c| eip_links(c, a_sess))
}

/// Check whether mutating `target_tab` (by tab id `0` / active or a background `slot.tab`) conflicts
/// with an active sketch, Edit in Place, dialog/tool, or active Assistant turn on a linked peer
/// open tab in the same assembly hierarchy.
pub(crate) fn linked_hierarchy_reserved(
    app: &SolveApp,
    target_tab: u64,
    req_turn: Option<&std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Option<String> {
    let n = app.docs.count();
    if n <= 1 {
        return None;
    }
    let target_idx = if target_tab == 0 || target_tab == app.docs.current_tab() {
        app.docs.active
    } else {
        app.docs.tab_index(target_tab).unwrap_or(app.docs.active)
    };
    let sessions = open_sessions(app);
    let eip_of = |i: usize| -> Option<&crate::edit_in_place::PartContext> {
        if i == app.docs.active {
            app.edit_in_place.active.as_ref().or(app.edit_in_place.pending.as_ref())
        } else {
            app.docs.slot(i).and_then(|s| s.edit_in_place.as_ref())
        }
    };
    let mut visited = vec![false; sessions.len()];
    let mut queue = std::collections::VecDeque::new();
    visited[target_idx] = true;
    queue.push_back(target_idx);
    while let Some(cur) = queue.pop_front() {
        for next in 0..sessions.len() {
            if visited[next] {
                continue;
            }
            if tabs_directly_linked(sessions[cur], eip_of(cur), sessions[next], eip_of(next)) {
                visited[next] = true;
                queue.push_back(next);
            }
        }
    }
    let active_turn = app.agent_chat.active_turn();
    for (idx, is_linked) in visited.into_iter().enumerate() {
        if !is_linked || idx == target_idx {
            continue;
        }
        let name = tab_name(app, sessions[idx]);
        if sessions[idx].active_sketch.is_some() {
            return Some(format!("Linked design \"{name}\" has an active sketch; finish it before modifying linked designs."));
        }
        if eip_of(idx).is_some() || (idx == app.docs.active && app.edit_in_place.refreshing()) {
            return Some(format!(
                "Linked design \"{name}\" is currently reserved by Edit in Place; finish Edit in Place before modifying linked designs."
            ));
        }
        let modal_busy = if idx == app.docs.active {
            app.dialog.is_some()
                || app.tool.is_some()
                || app.cable_route.is_some()
                || app.applying.is_some()
                || app.editing_state.is_some()
                || app.pending_feature_edit.is_some()
        } else {
            app.docs.slot(idx).is_some_and(|s| s.work.is_working() || s.pending_feature_edit.is_some())
        };
        if modal_busy {
            return Some(format!("Linked design \"{name}\" has an active edit or dialog; finish it before modifying linked designs."));
        }
        let peer_tab = if idx == app.docs.active { app.docs.current_tab() } else { app.docs.slot(idx).map_or(0, |s| s.tab) };
        let peer_turn_holds = peer_tab != 0
            && app.agent_chat.is_busy_on_tab(peer_tab)
            && !matches!((req_turn, active_turn.as_ref()), (Some(a), Some(b)) if std::sync::Arc::ptr_eq(a, b));
        let slot_turn_holds = idx != app.docs.active
            && app.docs.slot(idx).is_some_and(|s| {
                s.jobs.chat_jobs.has_chat_work()
                    || (s.agent_chat.has_active_turn()
                        && !matches!((req_turn, s.agent_chat.active_turn().as_ref()), (Some(a), Some(b)) if std::sync::Arc::ptr_eq(a, b)))
            });
        if peer_turn_holds || slot_turn_holds {
            return Some(format!(
                "Linked design \"{name}\" is reserved by an active Assistant turn; wait for it to finish before modifying linked designs."
            ));
        }
    }
    None
}

const ALREADY_OPEN_IN_OTHER_TAB_ERR: &str = "the design is already open in another tab; select that tab to continue in its own conversation, or enable \"Keep one chat across design tabs\" in Preferences → Assistant to switch across tabs in one conversation";

pub(crate) fn per_tab_cycle_refusal(id: &str) -> String {
    format!(
        "{} `{id}` cannot switch design tabs during a per-tab assistant turn; select the target tab directly, or enable \"Keep one chat across design tabs\" in Preferences → Assistant to switch across tabs in one conversation",
        solidcraft_control::NOT_RUN
    )
}

/// Select an already-open saved design without reloading or framing it. Identity is derived
/// from the current session path so Save As immediately changes which file the tab owns.
pub(crate) fn reuse_path(app: &mut SolveApp, path: &str) -> Result<bool, String> {
    reuse_path_read_only(app, path, false)
}

/// [`reuse_path`], setting `read_only` on the reused session before switching to it when
/// `read_only` is true so `switch` does not trigger unasked background link updates (#30071).
/// A file read-only on disk sets it too, as `doc.open` does for a file it reads (#35308), and a
/// design read-only only for that reason is writable again once its file is (#42728).
pub(crate) fn reuse_path_read_only(app: &mut SolveApp, path: &str, read_only: bool) -> Result<bool, String> {
    solidcraft_engine::io::vfs::check(path).map_err(|e| e.to_string())?;
    // Imports create unsaved designs, rather than owning their source file.
    if solidcraft_engine::io::is_step_path(path) || solidcraft_engine::io::is_mesh_path(path) {
        return Ok(false);
    }
    let on_disk = solidcraft_engine::io::safe_write::is_read_only_on_disk(std::path::Path::new(path));
    let matches = |s: &Session| s.path.as_deref().is_some_and(|p| same_path(p, path));
    let index = if matches(&app.session) {
        Some(app.docs.active)
    } else {
        app.docs.slots.iter().position(|s| s.as_ref().is_some_and(|s| matches(&s.session)))
    };
    let Some(index) = index else { return Ok(false) };
    let tool_turn = crate::agent_chat::dispatching_turn(app);
    let from_assistant = tool_turn.is_some() || app.agent_chat.following_document;
    let origin_tab = tool_turn
        .as_ref()
        .and_then(|turn| crate::agent_chat::turn_target_tab(app, turn))
        .or_else(|| app.agent_chat.target_tab())
        .unwrap_or_else(|| app.docs.current_tab());
    let target_tab = tab_for_index(app, index);
    if from_assistant && !app.preferences.agent_shared_session && target_tab != Some(origin_tab) {
        return Err(ALREADY_OPEN_IN_OTHER_TAB_ERR.into());
    }
    if from_assistant
        && !app.preferences.agent_follow_opened_tabs
        && !app.edit_in_place.pending_matches(path)
        && (index != app.docs.active || target_tab != Some(origin_tab))
    {
        let Some(tab_id) = target_tab else {
            return Ok(false);
        };
        set_tab_read_only(app, index, read_only, on_disk);
        if let Some(turn) = tool_turn.as_ref() {
            crate::agent_chat::rebind_turn_to_background_tab_for(app, turn, tab_id);
        } else {
            crate::agent_chat::rebind_turn_to_background_tab(app, tab_id);
        }
        return Ok(true);
    }
    if app.file_picker_busy() {
        return Err("finish choosing a file before switching designs".into());
    }
    // A queued Open can find a tab just opened behind this one. Switching to
    // it here would cancel the Apply that kept the first Open behind.
    if index != app.docs.active {
        check_cable_switch(app)?;
    }
    let writable_again = set_tab_read_only(app, index, read_only, on_disk);
    switch(app, index);
    if writable_again {
        crate::open_elsewhere::say_writable_again(app);
    }
    Ok(true)
}

/// Set the tab at `index` read-only when the open `asked` for it or its file is read-only `on_disk`.
/// Otherwise look at the file of a tab that is read-only only for that again; whether the tab just
/// became writable.
fn set_tab_read_only(app: &mut SolveApp, index: usize, asked: bool, on_disk: bool) -> bool {
    let session = if index == app.docs.active || app.docs.slots.is_empty() {
        &mut app.session
    } else if let Some(slot) = app.docs.slots.get_mut(index).and_then(Option::as_mut) {
        &mut slot.session
    } else {
        return false;
    };
    if asked || on_disk {
        session.set_read_only(asked);
        false
    } else {
        session.recheck_read_only()
    }
}

/// Stable tab id holding the session with `uid` (whether foreground or parked in background).
pub(crate) fn tab_for_uid(app: &SolveApp, uid: u64) -> Option<u64> {
    if app.session.uid == uid {
        return Some(app.docs.current_tab());
    }
    app.docs.slots.iter().flatten().find(|s| s.session.uid == uid).map(|s| s.tab)
}

/// Stable tab id holding the design saved at `path` (if any).
pub(crate) fn tab_for_path(app: &SolveApp, path: &str) -> Option<u64> {
    if app.session.path.as_deref().is_some_and(|p| same_path(p, path)) {
        return Some(app.docs.current_tab());
    }
    app.docs.slots.iter().flatten().find(|s| s.session.path.as_deref().is_some_and(|p| same_path(p, path))).map(|s| s.tab)
}

/// Whether two saved paths name one design file: [`vfs::same_file`](solidcraft_engine::io::vfs::same_file),
/// shared with the engine's file commands (#27594).
pub(crate) use solidcraft_engine::io::vfs::same_file as same_path;

/// Open `session` in a new tab after the active one, leaving the shown design as it is (a file
/// opened while the person is busy in another design). Its view is framed when it is shown.
pub(crate) fn open_tab_behind(app: &mut SolveApp, session: Session) -> Result<(), String> {
    let at = app.docs.active.saturating_add(1);
    open_tab_behind_at(app, session, at)
}

/// Open `session` in a new tab at place `at` among the tabs (past the last: at the end), leaving
/// the shown design as it is, as [`open_tab_behind`] does.
pub(crate) fn open_tab_behind_at(app: &mut SolveApp, mut session: Session, at: usize) -> Result<(), String> {
    let at = make_room(app, at)?;
    session.plugin_state.publish_user_settings().map_err(|e| e.to_string())?;
    let mut slot = DocSlot::new(session);
    slot.fit = true;
    slot.link_scope = app.docs.opening_scope.clone();
    app.docs.insert_slot(at, slot);
    Ok(())
}

/// Open `session` in a new tab after the active one and switch to it (`fit`: frame its model).
pub fn open_tab(app: &mut SolveApp, session: Session) -> Result<(), String> {
    let at = app.docs.active.saturating_add(1);
    open_tab_at(app, session, at)
}

/// Whether a design can be opened in a tab of its own now, or why not: not while a "save
/// changes?" prompt is open or tabs are being closed one after another, nor past [`MAX_OPEN`].
pub fn tab_room(app: &SolveApp) -> Result<(), String> {
    if app.docs.group.is_some() || app.docs.save_prompt_busy() {
        return Err(tr!(app, "document.finish_save_prompt").to_owned());
    }
    if app.docs.slots.len() >= MAX_OPEN {
        return Err(format!("at most {MAX_OPEN} designs can be open"));
    }
    Ok(())
}

/// The place a new tab asked for at `at` goes (past the last: at the end), with the first slot
/// made when there is none; refused while a "save changes?" prompt is open or no tab is left.
fn make_room(app: &mut SolveApp, at: usize) -> Result<usize, String> {
    if app.docs.group.is_some() {
        return Err(tr!(app, "document.finish_save_prompt").to_owned());
    }
    if app.docs.slots.is_empty() {
        app.docs.slots.push(None);
        app.docs.active = 0;
    }
    if app.docs.slots.len() >= MAX_OPEN {
        return Err(format!("at most {MAX_OPEN} designs can be open"));
    }
    Ok(at.min(app.docs.slots.len()))
}

/// Open `session` in a new tab at place `at` among the tabs (0 before the first, past the last at
/// the end) and switch to it, framing its model.
pub fn open_tab_at(app: &mut SolveApp, mut session: Session, at: usize) -> Result<(), String> {
    let at = make_room(app, at)?;
    session.plugin_state.publish_user_settings().map_err(|e| e.to_string())?;
    let mut slot = DocSlot::new(session);
    slot.link_scope = app.docs.opening_scope.clone();
    app.docs.insert_slot(at, slot);
    crate::agent_chat::follow_new_tab(app, |app| switch(app, at));
    crate::history_folds::load(app);
    app.fit_view();
    Ok(())
}

/// Is the active design an untouched new one (it can be replaced instead of opening a tab)?
pub fn active_is_blank(app: &SolveApp) -> bool {
    let s = &app.session;
    s.path.is_none() && s.doc.features.is_empty() && s.doc.params.is_empty() && s.doc.components.is_empty() && !s.is_dirty()
}

/// Whether [`adopt`] may replace the active blank design in place rather than opening a new tab.
/// An active, busy, queued, or starting Assistant turn/prompt on that tab keeps its own tab, and so
/// does a command still computing for that design: a paste into it would land in the other one.
pub(crate) fn can_replace_blank_on_adopt(app: &SolveApp) -> bool {
    if app.deferred.is_some() || !app.deferred_queue.is_empty() {
        return false;
    }
    // (its first feature is being computed: it is blank no longer, and leaving it says that the OK is cut off)
    if !active_is_blank(app) || app.applying.is_some() || crate::plugin_menu::form_waits_with_file(app) {
        return false;
    }
    if app.agent_chat.following_document {
        return true;
    }
    let chat = &app.agent_chat;
    let has_user_item = chat.items.iter().any(|i| matches!(i, crate::agent_chat::Item::User { .. }));
    let busy_starting = chat.state() == crate::agent_chat::State::Starting && has_user_item;
    if app.preferences.agent_shared_session {
        let on_active = crate::agent_chat::is_turn_on_active_tab(app);
        let active_turn_here = chat.has_active_turn() && on_active;
        let busy_here = chat.state() == crate::agent_chat::State::Busy && on_active;
        let held_here = chat.has_held() && on_active;
        return !active_turn_here && !busy_here && !busy_starting && !chat.has_queued() && !held_here && !app.chat_jobs.is_busy();
    }
    !chat.has_active_turn()
        && chat.state() != crate::agent_chat::State::Busy
        && !busy_starting
        && !chat.has_queued()
        && chat.pending.is_empty()
        && !chat.has_held()
        && !app.chat_jobs.is_busy()
}

/// Show `session` (a design built or read elsewhere): in place of a blank active design,
/// otherwise in a new tab. Whether it is shown (no tab left for it: the status says so).
pub fn adopt(app: &mut SolveApp, session: Session) -> bool {
    if can_replace_blank_on_adopt(app) {
        take_in_active(app, session, true)
    } else if let Err(e) = open_tab(app, session) {
        app.set_status(e, true);
        false
    } else {
        true
    }
}

/// The design rebuilt from a [`Session::provisional`] one that the active tab shows takes its
/// place there: the tab, its views and its camera stay as the person left them.
pub(crate) fn replace_provisional(app: &mut SolveApp, session: Session) -> bool {
    app.session.provisional && take_in_active(app, session, false)
}

/// The design rebuilt from a [`Session::provisional`] one in the tab numbered `tab`, behind the
/// one shown, takes its place there; its view stays as the person left it.
pub(crate) fn replace_provisional_behind(app: &mut SolveApp, tab: u64, mut session: Session) -> bool {
    let Some(index) = app.docs.provisional_behind(tab) else { return false };
    let Some(slot) = app.docs.slots.get_mut(index).and_then(Option::as_mut) else { return false };
    if session.plugin_state.publish_user_settings().is_err() {
        return false;
    }
    let rev = slot.session.revision;
    slot.session.replace_design(session);
    slot.session.invalidate_view(rev);
    slot.link_stamps.clear();
    release_panels(app);
    true
}

/// `session` in place of the active design (`fresh`: a design of its own, framed, in a tab
/// numbered anew; otherwise the same design, its tab, views and camera kept).
fn take_in_active(app: &mut SolveApp, mut session: Session, fresh: bool) -> bool {
    if let Err(error) = session.plugin_state.publish_user_settings() {
        app.set_status(error.to_string(), true);
        return false;
    }
    let rev = app.session.revision;
    crate::browser::discard_reveals(app);
    crate::semantic_content::leave_document(app);
    crate::dialogs::cancel(app);
    app.tool = None;
    app.bom = None;
    crate::design_properties::close_object(app);
    crate::sketch_attachment_ui::clear(app);
    crate::stand_up::clear_offer(app);
    app.session.replace_design(session);
    release_panels(app);
    forget_sketch_views(app);
    give_up_renames_of_other_designs(app);
    if fresh {
        reset_chat(app);
        close_design_windows(app);
        // Another design in the tab: what waits for the blank one's tab no longer does.
        app.docs.active_tab = next_tab();
        if app.agent_chat.following_document {
            crate::agent_chat::rebind_turn_tab(app);
        }
        app.docs.views = ViewSet::new();
        app.docs.navigation.clear();
    }
    // The blank design's record of its links goes with it; the new one's start now.
    app.docs.link_stamps.clear();
    if fresh {
        app.docs.link_scope = app.docs.opening_scope.clone();
    }
    crate::history_folds::load(app);
    crate::timeline_scope::reset(app);
    crate::render_workspace::reset_document(app);
    crate::drawing_workspace::reset_document(app);
    app.session.invalidate_view(rev);
    if fresh {
        app.cam = Camera { frame: app.session.doc.view_frame, ..Camera::default() };
    }
    *app.forms_prototype = Default::default();
    crate::forms_prototype::opened(app);
    if fresh {
        app.fit_view();
    }
    // The linked designs that changed while it was closed are read again (#9739): last, as a
    // read is taken up only by the design revision it started from. Not into a provisional
    // design: the rebuilt one that takes its place reads them.
    if !app.session.provisional {
        crate::linked_source::update_changed(app);
    }
    true
}

/// Show `session` in a new tab after the active one, even when the active design is blank
/// ([`adopt`] replaces a blank one). Whether it is shown (no tab left for it: the status says so).
pub fn adopt_in_new_tab(app: &mut SolveApp, session: Session) -> bool {
    match open_tab(app, session) {
        Ok(()) => true,
        Err(e) => {
            app.set_status(e, true);
            false
        }
    }
}

/// Both the window command and a queued open answer from the tab they found, which can
/// be behind the one shown. Keep the path each caller used for its reply. The disk is given as the
/// reason only when it is: not for a design that an open asked to be read-only.
pub(crate) fn reused_open_reply(s: &Session, path: &str) -> Result<Value, String> {
    use solidcraft_engine::schema::file::ReusedDesign;
    serde_json::to_value(ReusedDesign {
        path: path.to_owned(),
        features: s.doc.features.len(),
        errors: s.model.results.iter().filter(|r| r.error.is_some()).count(),
        name: s.doc.name.clone(),
        already_open: true,
        reloaded: false,
        dirty: s.is_dirty(),
        read_only: s.read_only,
        read_only_on_disk: s.read_only_on_disk && solidcraft_engine::io::safe_write::is_read_only_on_disk(std::path::Path::new(path)),
    })
    .map_err(|e| format!("doc.open: {e}"))
}

/// Run `id` (`file.new` or `doc.open`, given `new_tab`, or one that [`run_beside`] keeps apart) in a tab of its own: a blank tab opens
/// after the active one and is shown, then the command runs in it as it would in any tab. When the
/// command fails the tab closes again and the design that was shown comes back, as nothing had
/// happened. `new_tab` is taken off the parameters: the engine has no tabs.
pub(crate) fn run_in_new_tab(app: &mut SolveApp, id: &str, params: Value) -> Result<Value, String> {
    // A design already open in a tab is shown, as the control channel's loader shows it: opening
    // it again would make a second copy and could lose the unsaved edits of the first.
    let request_read_only = params.get("read_only").and_then(Value::as_bool) == Some(true);
    if id == "doc.open"
        && let Some(path) = params.get("path").and_then(Value::as_str)
        && params
            .as_object()
            .is_some_and(|p| p.iter().all(|(key, value)| key == "path" || value.is_null() || (key == "read_only" && value.is_boolean())))
        && !(request_read_only && session_at(app, path).is_some_and(Session::is_dirty))
        && reuse_path_read_only(app, path, request_read_only)?
    {
        let s = session_at(app, path).unwrap_or(&app.session);
        return reused_open_reply(s, path);
    }
    let tool_turn = crate::agent_chat::dispatching_turn(app);
    let from_assistant = tool_turn.is_some() || app.agent_chat.following_document;
    if from_assistant && !app.preferences.agent_follow_opened_tabs {
        open_tab_behind(app, Session::new_design("Untitled"))?;
        let at = app.docs.active + 1;
        let app_only = app.docs.app_only_caller;
        let result = {
            let SolveApp { docs, personal_materials, preferences, ui, .. } = app;
            let Some(slot) = docs.slots.get_mut(at).and_then(Option::as_mut) else {
                return Err("background tab unavailable".into());
            };
            crate::prefs::apply_new_design_to_session(&mut slot.session, personal_materials, preferences);
            slot.session.execute(id, &params).map_err(|e| e.to_string()).map(|mut reply| {
                // Shown later, it reads its links by itself within the folders of the model that opened
                // it, as a design opened in front does (`SolveApp::run`).
                slot.link_scope = solidcraft_engine::io::vfs::current_scope().filter(|_| app_only);
                if matches!(id, "doc.open" | "doc.recover") {
                    home_when_shown(slot, ui.up_axis);
                }
                if id == "file.new"
                    && let Some(obj) = reply.as_object_mut()
                {
                    obj.insert("document_id".into(), json!(slot.session.document_id));
                }
                (slot.tab, reply)
            })
        };
        return match result {
            Ok((tab_id, reply)) => {
                if let Some(turn) = tool_turn.as_ref() {
                    crate::agent_chat::rebind_turn_to_background_tab_for(app, turn, tab_id);
                } else {
                    crate::agent_chat::rebind_turn_to_background_tab(app, tab_id);
                }
                Ok(reply)
            }
            Err(e) => {
                close_opened(app, at);
                Err(e)
            }
        };
    }
    check_cable_switch(app)?;
    let before = app.docs.active;
    open_tab(app, Session::new_design("Untitled"))?;
    crate::prefs::apply_new_design(app);
    let at = app.docs.active;
    match app.run(id, params) {
        Ok(mut reply) => {
            if id == "file.new"
                && let Some(reply) = reply.as_object_mut()
            {
                reply.insert("document_id".into(), json!(app.session.document_id));
            }
            Ok(reply)
        }
        Err(e) => {
            // Back to the design that was shown, then the tab that was opened for this goes.
            switch(app, before);
            close_opened(app, at);
            Err(e)
        }
    }
}

/// `new_tab` of a `file.new` or `doc.open`: whether it is true, taken off `params` (the engine
/// refuses it, as it has one design and no tabs). Left out, null or false it changes nothing. A
/// value that is no boolean stays in `params`, so the engine's own contract check sees it.
pub(crate) fn take_new_tab(params: &mut Value) -> bool {
    let Some(p) = params.as_object_mut() else { return false };
    match p.get("new_tab") {
        Some(Value::Bool(_) | Value::Null) => p.remove("new_tab") == Some(Value::Bool(true)),
        _ => false,
    }
}

/// `p` as the contract type `T`; no parameters at all (`null`) is the empty object.
fn read_params<T: serde::de::DeserializeOwned>(command: &str, p: &Value) -> Result<T, String> {
    let p = if p.is_null() { json!({}) } else { p.clone() };
    serde_json::from_value(p).map_err(|e| format!("{command}: {e}"))
}

/// The `note` of a `document.activate` the Assistant sent while Follow tabs opened by the Assistant
/// is off: the design stays behind the one shown, and the turn goes on with it there.
const ACTIVATED_IN_BACKGROUND: &str = "Not brought to the front: Follow tabs opened by the Assistant is off, so the window keeps \
     showing the design the person is on. Your next commands act on this design in its background tab, where commands that \
     need it on screen (inserting a file, picking in the viewport, ui.screenshot) are refused. Ask the \
     person to show this tab, or to turn that setting on and then send document.activate again, before such a command.";

/// `document.list` and `document.activate`: the window answers them for every design tab, as the
/// engine, with one design, cannot. Ids are the ones `document.revision` gives.
pub(crate) fn command(app: &mut SolveApp, id: &str, p: &Value) -> Result<Value, String> {
    use solidcraft_engine::schema::documents::{
        DocumentActivateParams, DocumentActivateResult, DocumentListParams, DocumentListResult, OpenDocument,
    };
    let reply = |value: Result<Value, serde_json::Error>| value.map_err(|e| format!("{id}: {e}"));
    if id == "document.list" {
        let DocumentListParams {} = read_params(id, p)?;
        // An Assistant turn working in a background tab acts on that tab's design, not on the
        // shown one.
        let active = crate::agent_chat::dispatching_turn(app)
            .and_then(|turn| crate::agent_chat::turn_target_tab(app, &turn))
            .and_then(|tab| app.docs.tab_index(tab))
            .unwrap_or(app.docs.active);
        let sessions = open_sessions(app);
        let active_document_id = sessions.get(active).map_or_else(|| app.session.document_id.clone(), |s| s.document_id.clone());
        let documents: Vec<OpenDocument> = sessions
            .into_iter()
            .enumerate()
            .map(|(i, s)| OpenDocument {
                document_id: s.document_id.clone(),
                name: tab_name(app, s),
                // A caller kept to some folders is not told where a design outside them lives.
                path: s.path.clone().filter(|p| solidcraft_engine::io::vfs::check(p).is_ok()),
                active: i == active,
                dirty: cable_applying(app, i) || s.is_dirty(),
            })
            .collect();
        return reply(serde_json::to_value(DocumentListResult {
            shown_document_id: Some(app.session.document_id.clone()).filter(|shown| *shown != active_document_id),
            active_document_id,
            documents,
            // The File / Start page hides every design tab (#24254).
            start_page: app.home.open,
            param_warnings: Vec::new(),
        }));
    }
    let request: DocumentActivateParams = read_params(id, p)?;
    let at = open_sessions(app)
        .iter()
        .position(|s| s.document_id == request.document_id)
        .ok_or("document.activate: no open design has that document_id (document.list names the open designs)")?;
    // The folder limits that opening the file would meet, as `reuse_path` applies them.
    if let Some(path) = open_sessions(app)[at].path.as_deref() {
        // A fixed message: `vfs::check`'s names the path, which `document.list` leaves out.
        if solidcraft_engine::io::vfs::check(path).is_err() {
            return Err("document.activate: that design is outside the folders this caller may use".into());
        }
    }
    let tool_turn = crate::agent_chat::dispatching_turn(app);
    let from_assistant = tool_turn.is_some() || app.agent_chat.following_document;
    let origin_tab = tool_turn
        .as_ref()
        .and_then(|turn| crate::agent_chat::turn_target_tab(app, turn))
        .or_else(|| app.agent_chat.target_tab())
        .unwrap_or_else(|| app.docs.current_tab());
    let target_tab = tab_for_index(app, at);
    if from_assistant && !app.preferences.agent_shared_session && target_tab != Some(origin_tab) {
        return Err(ALREADY_OPEN_IN_OTHER_TAB_ERR.into());
    }
    if from_assistant && !app.preferences.agent_follow_opened_tabs && at != app.docs.active {
        let Some(tab_id) = target_tab else {
            return Err("document.activate: the design could not be activated".into());
        };
        if let Some(turn) = tool_turn.as_ref() {
            crate::agent_chat::rebind_turn_to_background_tab_for(app, turn, tab_id);
        } else {
            crate::agent_chat::rebind_turn_to_background_tab(app, tab_id);
        }
        let sessions = open_sessions(app);
        let s = &sessions[at];
        // Not shown: the reply says so, so the next refused command is no surprise.
        return reply(serde_json::to_value(DocumentActivateResult {
            document_id: s.document_id.clone(),
            name: tab_name(app, s),
            path: s.path.clone(),
            background: true,
            note: Some(ACTIVATED_IN_BACKGROUND.into()),
            param_warnings: Vec::new(),
        }));
    }
    if at != app.docs.active {
        if app.docs.group.is_some() || app.docs.save_prompt_busy() {
            return Err("finish the save prompt before showing another design".into());
        }
        check_cable_switch(app)?;
        switch(app, at);
        if app.docs.active != at {
            return Err("document.activate: the design could not be shown".into());
        }
    } else if app.preferences.agent_shared_session && from_assistant {
        crate::agent_chat::switch_shared_turn_to_active_tab(app);
    }
    // Shown means on screen: the File / Start page steps aside, as Back to the design does (#24254).
    app.home.open = false;
    let s = &app.session;
    reply(serde_json::to_value(DocumentActivateResult {
        document_id: s.document_id.clone(),
        name: tab_name(app, s),
        path: s.path.clone(),
        background: false,
        note: None,
        param_warnings: Vec::new(),
    }))
}

/// The active design as its file holds it (`document.export`): what a host that keeps the files
/// itself writes (#8517). `text` is the design's JSON, the same a `.json` design file holds, and
/// `revision` is the one `document.revision` names this state by, and `document_id` the id it
/// gives for this design.
pub fn export(session: &mut Session) -> Result<Value, String> {
    let revision = session.design_revision();
    let design = session.design();
    let text = String::from_utf8(solidcraft_engine::io::write_design(&design).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let id = &session.document_id;
    Ok(json!({"document_id": id, "name": design.name, "revision": revision, "dirty": session.is_dirty(), "format": "json", "text": text}))
}

/// Replace the active design with one a host kept (`document.import {text, name?}`): the text of
/// a design file (its JSON, as `document.export` gives it). It opens saved, with nothing to undo,
/// in the active design's place: as a design opened in a tab of its own, with that tab closed
/// without asking. An active design with unsaved changes stays open instead (`kept_open`), except
/// where a page embeds the app: that page keeps the designs. A text that does not read changes nothing.
pub fn import(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    check_noninteractive_idle(app)?;
    check_cable_switch(app)?;
    let text = p.get("text").and_then(Value::as_str).ok_or("missing `text` (the design's JSON)")?;
    let mut doc = solidcraft_engine::io::read_design(text.as_bytes()).map_err(|e| e.to_string())?;
    if let Some(name) = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) {
        doc.name = name.to_string();
    }
    // Like a design opened from a file, it comes in without its print faces unless they are kept
    // (#11512); dropped before the session starts, so it still opens saved with nothing to undo.
    if !app.preferences.keep_print_faces {
        doc.print_faces.clear();
    }
    let replaced = app.docs.active;
    let left = (shown_unsaved(app) && !has_no_tabs(app)).then(|| Beside { opened: 0, left: 0, kept: left_open(app), held: None });
    if left.is_some() {
        room_beside(app)?;
    }
    let session = Session::opened_from_text(doc, app.session.validation());
    open_tab(app, session)?;
    if left.is_none() {
        close(app, replaced, true);
    }
    let errors = app.session.model.results.iter().filter(|r| r.error.is_some()).count();
    let revision = app.session.design_revision();
    let mut reply = json!({"name": app.session.doc.name, "features": app.session.doc.features.len(), "errors": errors, "revision": revision});
    if let Some(left) = left {
        left.tell(&app.session.document_id, &mut reply);
    }
    Ok(reply)
}

/// The host saved the design at `revision` (`document.saved`): it counts as saved from there.
/// Refused when the design has changed since.
pub fn saved(session: &mut Session, p: &Value) -> Result<Value, String> {
    let revision = p.get("revision").and_then(Value::as_u64).ok_or("missing `revision`")?;
    let now = session.design_revision();
    if revision != now {
        return Err(format!("the design changed since revision {revision} (now {now})"));
    }
    session.mark_saved();
    Ok(json!({"revision": revision, "dirty": session.is_dirty()}))
}

/// A new, empty design in its own tab. One that is already empty keeps its tab and still
/// takes Units of new designs (#1205): a launch starts on that empty design, so returning
/// here used to leave it in millimetres.
pub fn new_design(app: &mut SolveApp) {
    if app.file_picker_busy() {
        return;
    }
    app.home.open = false;
    if active_is_blank(app) {
        crate::prefs::apply_new_design(app);
        // A blank tab kept for New Design is a Unified design's again, after New Part.
        app.session.save_extension = None;
        return;
    }
    if let Err(e) = open_tab(app, Session::new_design("Untitled")) {
        app.set_status(e, true);
    } else {
        crate::prefs::apply_new_design(app);
    }
}

/// Create a new tab directly; the File view chooses units before using [`new_design`].
/// An untouched blank launch design is reused.
pub fn new_tab(app: &mut SolveApp) {
    if app.file_picker_busy() {
        return;
    }
    if app.home.open && active_is_blank(app) {
        new_design(app);
        return;
    }
    app.home.open = false;
    if let Err(e) = open_tab(app, Session::new_design("Untitled")) {
        app.set_status(e, true);
    } else {
        crate::prefs::apply_new_design(app);
    }
}

/// Before opening a file: a fresh tab unless the active design is blank. The empty design,
/// new or already showing, takes Units of new designs so a cancelled open is not millimetres
/// when the preference says otherwise.
pub fn prepare_open(app: &mut SolveApp) {
    if active_is_blank(app) {
        crate::prefs::apply_new_design(app);
        return;
    }
    if let Err(e) = open_tab(app, Session::new_design("Untitled")) {
        app.set_status(e, true);
    } else {
        crate::prefs::apply_new_design(app);
    }
}

fn resolve_then_activate(app: &SolveApp, closing_index: usize, then_activate: &str) -> Result<usize, String> {
    if then_activate.len() > 128 {
        return Err("document.close: no open design has that then_activate document_id (document.list names the open designs)".into());
    }
    let sessions = open_sessions(app);
    let Some(idx) = sessions.iter().position(|s| s.document_id == then_activate) else {
        return Err("document.close: no open design has that then_activate document_id (document.list names the open designs)".into());
    };
    if idx == closing_index {
        return Err("document.close: then_activate cannot name the design being closed".into());
    }
    if sessions[idx].path.as_deref().is_some_and(|p| solidcraft_engine::io::vfs::check(p).is_err()) {
        return Err("document.close: the target design is outside the folders this caller may use".into());
    }
    Ok(idx)
}

fn mru_next_tab(app: &SolveApp, closing_index: usize) -> usize {
    app.docs
        .recent_tabs
        .iter()
        .rev()
        .filter_map(|&id| app.docs.tab_index(id))
        .find(|&idx| idx != closing_index)
        .unwrap_or_else(|| if closing_index + 1 < app.docs.count() { closing_index + 1 } else { closing_index - 1 })
}

/// Why the Assistant keeps background tab `tab_id` from closing, if it does. `own_turn`: the request
/// comes from the shown conversation's running turn, which may close the tab it is attached to.
fn assistant_close_refusal(app: &SolveApp, slot: &DocSlot, tab_id: u64, own_turn: bool) -> Option<String> {
    if let Some(call) = slot.jobs.chat_jobs.chat_work_label() {
        return Some(format!(
            "cannot close a design tab while an Assistant call is still running or waiting on it (`{call}`); close it once that call has answered"
        ));
    }
    if slot.agent_chat.has_active_turn() {
        return Some("cannot close a design tab while its own Assistant conversation has a message running".into());
    }
    if !own_turn && app.agent_chat.is_busy_on_tab(tab_id) {
        return Some("cannot close a design tab while an Assistant turn is working on it: the running turn is attached to that tab".into());
    }
    None
}

/// Close only the specified clean background `tab_id` for control/MCP `document.close { document }`,
/// without changing the active tab unless `then_activate` asks for another tab. `turn` is the
/// Assistant turn that sent the request, if any: when that turn is attached to `tab_id` (it opened
/// or showed it behind the active tab), it moves to the tab shown after the close.
pub(crate) fn close_clean_tab(
    app: &mut SolveApp,
    tab_id: u64,
    p: &Value,
    turn: Option<&std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<Value, String> {
    use solidcraft_engine::schema::documents::{DocumentCloseParams, DocumentCloseResult};
    let request: DocumentCloseParams = read_params("document.close", p)?;
    let Some(at) = app.docs.tab_index(tab_id) else {
        return Err("document.close: no open design matches that tab".into());
    };
    if at == app.docs.active {
        return close_clean(app, p);
    }
    let activate_after = match request.then_activate.as_deref() {
        Some(target) => {
            let target_idx = resolve_then_activate(app, at, target)?;
            Some(tab_id_mut(app, target_idx))
        }
        None => None,
    };
    let Some(slot) = app.docs.slot(at) else {
        return Err("document.close: background tab unavailable".into());
    };
    if let Some(id) = request.document_id.as_deref()
        && id != slot.session.document_id
    {
        return Err("the targeted document changed; nothing was closed".into());
    }
    let own_turn = turn.filter(|t| {
        t.load(std::sync::atomic::Ordering::Relaxed) && app.agent_chat.active_turn().is_some_and(|active| std::sync::Arc::ptr_eq(&active, t))
    });
    if let Some(reason) = assistant_close_refusal(app, slot, tab_id, own_turn.is_some()) {
        return Err(reason);
    }
    if let Some(path) = slot.session.path.as_deref()
        && solidcraft_engine::io::vfs::check(path).is_err()
    {
        return Err("document.close: that design is outside the folders this caller may use".into());
    }
    if app.file_picker_busy()
        || app.file_load.holds_tab(tab_id, slot.session.path.as_deref())
        || app.saving.is_some()
        || app.docs.save_prompt_busy()
        || app.docs.group.is_some()
    {
        return Err("finish the file operation or save prompt before closing a document".into());
    }
    let discard = request.discard.unwrap_or(false);
    // Without Follow, the Assistant changes where it works, not which tab is shown.
    let show_after = activate_after.filter(|_| turn.is_none() || app.preferences.agent_follow_opened_tabs);
    if (!discard && cable_applying(app, at)) || (show_after.is_some_and(|tab| tab != app.docs.current_tab()) && cable_applying(app, app.docs.active))
    {
        return Err(tr!(app, "ui.cable.finish_first").to_owned());
    }
    if !discard && dirty(app, at) {
        return Err(if slot_pending(app, slot) { WAITING_CLOSE_ERROR.into() } else { dirty_close_error(slot.session.read_only) });
    }
    let closed = slot.session.document_id.clone();
    // The turn moves onto `then_activate` whenever its own request names it (like
    // `document.activate`), or goes on in the tab shown after closing the tab it worked on.
    if let Some(turn) = own_turn
        && (activate_after.is_some() || app.agent_chat.is_busy_on_tab(tab_id))
    {
        let landing = activate_after.unwrap_or_else(|| app.docs.active_tab());
        crate::agent_chat::rebind_turn_to_background_tab_for(app, turn, landing);
    }
    close_with_next(app, at, false, discard, None);
    if app.docs.tab_open(tab_id) {
        return Err("the targeted design could not be closed".into());
    }
    if let Some(target_tab) = show_after
        && let Some(new_idx) = app.docs.tab_index(target_tab)
        && new_idx != app.docs.active
    {
        switch(app, new_idx);
    }
    let active_idx =
        own_turn.and_then(|t| crate::agent_chat::turn_target_tab(app, t)).and_then(|tab| app.docs.tab_index(tab)).unwrap_or(app.docs.active);
    let active_id = open_sessions(app).get(active_idx).unwrap_or(&&app.session).document_id.clone();
    serde_json::to_value(DocumentCloseResult {
        closed_document_id: closed,
        document_id: active_id.clone(),
        active_document_id: active_id,
        documents: app.docs.count(),
        param_warnings: Vec::new(),
    })
    .map_err(|e| format!("document.close: {e}"))
}

/// Close only the active clean design for the control API and `document.close`. The optional
/// `document_id` guards against a tab switch between inspection and closing (#18781, Part of #23624).
pub(crate) fn close_clean(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    use solidcraft_engine::schema::documents::{DocumentCloseParams, DocumentCloseResult};
    let request: DocumentCloseParams = read_params("document.close", p)?;
    if let Some(id) = request.document_id.as_deref()
        && id != app.session.document_id
    {
        return Err(close_guard_error(app, id));
    }
    if app.agent_chat.following_document && !app.preferences.agent_shared_session {
        return Err("cannot close a design tab during an assistant turn unless shared session across tabs is enabled".into());
    }
    // Enforce the same folder scope as `document.activate`: a scoped caller cannot close an
    // outside design or land on an outside neighbour/MRU tab by closing the current one.
    if let Some(path) = app.session.path.as_deref()
        && solidcraft_engine::io::vfs::check(path).is_err()
    {
        return Err("document.close: that design is outside the folders this caller may use".into());
    }
    let next_override = if app.docs.count() > 1 {
        let next = match request.then_activate.as_deref() {
            Some(id) => resolve_then_activate(app, app.docs.active, id)?,
            None => mru_next_tab(app, app.docs.active),
        };
        if let Some(path) = open_sessions(app)[next].path.as_deref()
            && solidcraft_engine::io::vfs::check(path).is_err()
        {
            return Err("document.close: the next design is outside the folders this caller may use".into());
        }
        Some(next)
    } else if request.then_activate.is_some() {
        return Err("document.close: no open design has that then_activate document_id (document.list names the open designs)".into());
    } else {
        None
    };
    if app.file_picker_busy() || app.file_load.busy() || app.saving.is_some() || app.docs.save_prompt_busy() || app.docs.group.is_some() {
        return Err("finish the file operation or save prompt before closing a document".into());
    }
    let discard = request.discard.unwrap_or(false);
    if !discard && cable_applying(app, app.docs.active) {
        return Err(tr!(app, "ui.cable.finish_first").to_owned());
    }
    if app.docs.count() == 1 && active_is_blank(app) {
        return Err("no open design to close".into());
    }
    if !discard && dirty(app, app.docs.active) {
        return Err(if crate::weld_wait::pending(app) { WAITING_CLOSE_ERROR.into() } else { dirty_close_error(app.session.read_only) });
    }
    // Agents act for the user and may close any tab, including one whose assistant is busy: the
    // busy-tab question is for people clicking the tab's ×, so `document.close` answers it here.
    if tab_assistant_busy(app, app.docs.active) {
        let tab = tab_id_mut(app, app.docs.active);
        app.docs.busy_close_confirmed = Some(tab);
    }
    let closed = app.session.document_id.clone();
    close_with_next(app, app.docs.active, false, discard, next_override);
    if app.session.document_id == closed {
        return Err("the active design could not be closed".into());
    }
    let active_idx = crate::agent_chat::dispatching_turn(app)
        .and_then(|t| crate::agent_chat::turn_target_tab(app, &t))
        .and_then(|tab| app.docs.tab_index(tab))
        .unwrap_or(app.docs.active);
    let active_id = open_sessions(app).get(active_idx).unwrap_or(&&app.session).document_id.clone();
    serde_json::to_value(DocumentCloseResult {
        closed_document_id: closed,
        document_id: active_id.clone(),
        active_document_id: active_id,
        documents: app.docs.count(),
        param_warnings: Vec::new(),
    })
    .map_err(|e| format!("document.close: {e}"))
}

/// Why `document.close` refused a `document_id` that is not the active design's: it names another
/// open tab (the call closes only the active one), or no open design at all.
fn close_guard_error(app: &SolveApp, id: &str) -> String {
    if open_sessions(app).iter().any(|s| s.document_id == id) {
        "that document_id is an open design but not the active one; nothing was closed (document.close closes the active design: pass the design as `document` to close it behind the shown one, or show it first with document.activate)".into()
    } else {
        "no open design has that document_id; nothing was closed (document.list names the open designs)".into()
    }
}

/// [`crate::weld_wait::pending`] of a design in a tab not shown.
pub(crate) fn slot_pending(app: &SolveApp, slot: &DocSlot) -> bool {
    let kept = !slot.session.provisional && app.rebuild_queue.iter().any(|(tab, _, _)| *tab == slot.tab);
    kept || slot.jobs.is_busy() || slot.work.dialog.as_ref().is_some_and(crate::weld_wait::ok_held)
}

const WAITING_CLOSE_ERROR: &str = "something the user asked for in the design is not done yet (it is computed, or waits for a weld): call document.close again, or pass discard: true to drop it";

fn dirty_close_error(read_only: bool) -> String {
    if read_only {
        "the design was opened read-only and has unsaved changes; keep them with file.save_as, or pass discard: true to drop them".into()
    } else {
        "the design has unsaved changes; save it before document.close, or pass discard: true to drop them".into()
    }
}

fn tab_id_mut(app: &mut SolveApp, i: usize) -> u64 {
    if i == app.docs.active || app.docs.slots.is_empty() { app.docs.active_tab() } else { app.docs.slot(i).map_or(0, |slot| slot.tab) }
}

/// Whether tab `i` has an active assistant task that closing it would stop.
pub(crate) fn tab_assistant_busy(app: &SolveApp, i: usize) -> bool {
    if app.agent_chat.following_document || i >= app.docs.count() {
        return false;
    }
    let tab_id = if i == app.docs.active || app.docs.slots.is_empty() { app.docs.current_tab() } else { app.docs.slot(i).map_or(0, |slot| slot.tab) };
    if app.preferences.agent_shared_session {
        return app.agent_chat.is_busy_on_tab(tab_id)
            || (i == app.docs.active
                && (app.agent_chat.state() == crate::agent_chat::State::Busy || app.agent_chat.has_active_turn())
                && app.agent_chat.target_tab().is_none());
    }
    let chat = if i == app.docs.active || app.docs.slots.is_empty() { Some(&app.agent_chat) } else { app.docs.slot(i).map(|slot| &slot.agent_chat) };
    chat.is_some_and(|chat| chat.state() == crate::agent_chat::State::Busy || chat.has_active_turn()) || app.agent_chat.is_busy_on_tab(tab_id)
}

/// Close tab `i`: asks first when an assistant is busy on it or when it has unsaved changes
/// (`force`: close anyway).
pub fn close(app: &mut SolveApp, i: usize, force: bool) {
    close_with_next(app, i, force, force, None);
}

/// Close the tab at `at` that was opened for a request, with nothing asked. A question that waits for
/// an answer about another tab stays, and stays about that tab.
fn close_opened(app: &mut SolveApp, at: usize) {
    let (count, docs) = (app.docs.count(), &mut app.docs);
    let asked = (docs.closing, docs.closing_busy, docs.busy_close_confirmed);
    close(app, at, true);
    if app.docs.count() == count {
        return;
    }
    let docs = &mut app.docs;
    docs.closing = asked.0.filter(|place| *place != at);
    docs.closing_busy = asked.1.filter(|place| *place != at);
    docs.busy_close_confirmed = asked.2;
    for list in docs.quitting.iter_mut().chain(&mut docs.batch) {
        list.retain(|place| *place != at);
    }
    docs.asked_places().filter(|place| **place > at).for_each(|place| *place -= 1);
}

/// [`close`], showing tab `next_override` next when given. `discard` drops unsaved changes
/// without asking; only `force` also passes a busy assistant or another close's question.
fn close_with_next(app: &mut SolveApp, i: usize, force: bool, discard: bool, next_override: Option<usize>) {
    if app.docs.group.is_some() || app.file_picker_busy() || (!force && (app.docs.closing.is_some() || app.docs.closing_busy.is_some())) {
        return;
    }
    let n = app.docs.count();
    if i >= n {
        return;
    }
    if !discard && cable_applying(app, i) {
        finish_cable_first(app);
        return;
    }
    let tab_id = tab_id_mut(app, i);
    if !force && tab_assistant_busy(app, i) && app.docs.busy_close_confirmed != Some(tab_id) {
        app.docs.closing_busy = Some(i);
        return;
    }
    app.docs.closing_busy = None;
    if !discard && dirty(app, i) {
        app.docs.closing = Some(i);
        return;
    }
    app.docs.closing = None;
    app.docs.busy_close_confirmed = None;
    let closing_tab = if i == app.docs.active { app.docs.current_tab() } else { app.docs.slots[i].as_ref().map_or(0, |slot| slot.tab) };
    let closing_shared_busy = app.preferences.agent_shared_session
        && !app.agent_chat.following_document
        && (app.agent_chat.is_busy_on_tab(closing_tab)
            || (i == app.docs.active
                && app.agent_chat.target_tab().is_none()
                && (app.agent_chat.state() == crate::agent_chat::State::Busy || app.agent_chat.has_active_turn())));
    let closing_uid = if i == app.docs.active { Some(app.session.uid) } else { app.docs.slots[i].as_ref().map(|slot| slot.session.uid) };
    // Last, before anything is let go: a design no dialog could save keeps its latest state.
    if closing_uid.is_some_and(|uid| !crate::recovery_ui::settle_kept_copy(app, uid)) {
        return;
    }
    remember_views(app, i);
    if let Some(uid) = closing_uid {
        crate::render_workspace::prepare::document_closing(app, uid);
        crate::plugin_menu::document_closing(&mut app.plugin_menu, uid);
        app.viewport.ink_selected_paths.retain(|(session, _, _), _| *session != uid);
        app.menu.confirm.take_if(|p| p.session == uid);
    }
    if n <= 1 {
        crate::browser::discard_reveals(app);
        crate::semantic_content::leave_document(app);
        // The last design: a blank one takes its place. When the active assistant turn requested
        // closing this tab (shared session), continue it after `replace_design` so the turn's undo
        // boundary targets the new blank session rather than the closed one (Part of #23624).
        let following = app.agent_chat.following_document;
        if !following {
            if closing_shared_busy {
                crate::agent_chat::leave_document(app);
            }
            reset_chat(app);
        }
        if let Some(a) = app.autosave.as_mut().and_then(|a| a.active.take()) {
            a.discard();
        }
        // What it had computing goes with it: the blank design waits for none of it, nor is told
        // which of the closed one's links were broken.
        app.breaking_links.clear();
        app.pastes.clear();
        app.cancel_computing();
        app.big_operation = false;
        crate::sketch_text_move::cancel_drag(app);
        let rev = app.session.revision;
        crate::dialogs::cancel(app);
        app.tool = None;
        app.bom = None;
        crate::stand_up::clear_offer(app);
        let mut old = app.session.replace_design_keeping_old(Session::new_design("Untitled"));
        old.release_for_close();
        *app.forms_prototype = Default::default();
        forget_sketch_views(app);
        give_up_renames_of_other_designs(app);
        close_design_windows(app);
        if following {
            reset_chat(app);
        }
        app.session.revision = rev + 1;
        crate::prefs::apply_new_design(app);
        app.cam = Camera::default();
        app.fit_view();
        put_view(app, DocView::default());
        // Behind the start page neither the view nor the Browser asks about the blank design, and
        // what they kept of the closed one would stay.
        forget_closed(app);
        crate::browser::forget_model(app);
        // The remembered views stay where they are kept, the closed design's just added.
        let view_memory = std::mem::take(&mut app.docs.view_memory);
        app.docs = Documents { view_memory, last_closed: true, ..Documents::default() };
        if following {
            crate::agent_chat::rebind_turn_tab(app);
        }
        app.edit_in_place = Default::default();
        app.home.open = app.preferences.show_home_on_startup;
        crate::plugin_events::observe(app);
        release_panels(app);
        free_off_window(old);
        return;
    }
    if closing_shared_busy
        || (app.docs.slot_for_tab(closing_tab).is_some() && !app.agent_chat.following_document && app.agent_chat.is_busy_on_tab(closing_tab))
    {
        crate::agent_chat::leave_document(app);
    }
    if i == app.docs.active {
        // Show `next_override` (if given) or a neighbour first, then drop this one.
        let next = next_override.filter(|&idx| idx < n && idx != i).unwrap_or_else(|| if i + 1 < n { i + 1 } else { i - 1 });
        switch(app, next);
        forget_closed(app);
    }
    let mut closed = None;
    if let Some(mut slot) = app.docs.slots.remove(i) {
        app.docs.recent_tabs.retain(|&id| id != closing_tab);
        slot.agent_chat.disconnect_document(&mut slot.session, false);
        slot.jobs.chat_jobs.cancel_all();
        slot.session.release_for_close();
        if let Some(a) = slot.autosave {
            a.discard();
        }
        closed = Some(slot.session);
    }
    if app.docs.active > i {
        app.docs.active -= 1;
    }
    release_panels(app);
    // The rest of the tab is gone; only the design is left, as memory.
    if let Some(session) = closed {
        free_off_window(session);
    }
}

/// Free a closed design on a thread of its own: a large one takes a good part of a second to
/// free. The window's caches hold its model state and meshes for a few more frames and would be
/// the last to let go of them: the thread keeps its own hold of them until the window has let go,
/// or for [`HOLD`] at most (then it is as before). Where no thread starts (the browser has none,
/// or the system refuses one) `spawn` drops the work it was given: the design is freed here, at once.
fn free_off_window(session: Session) {
    const HOLD: std::time::Duration = std::time::Duration::from_secs(10);
    // The model, and where an assembly's parts are placed.
    let state = session.model.state();
    let world = session.cached_world_state().filter(|world| !std::sync::Arc::ptr_eq(world, &state));
    let mut states: Vec<_> = std::iter::once(state).chain(world).collect();
    let mut meshes: Vec<_> = states.iter().flat_map(|state| &state.bodies).filter_map(|body| body.cached_mesh()).collect();
    meshes.sort_by_key(|mesh| std::sync::Arc::as_ptr(mesh) as usize);
    meshes.dedup_by(|a, b| std::sync::Arc::ptr_eq(a, b));
    let _ = crate::worker::spawn_with_main_stack("closed design", move || {
        let began = std::time::Instant::now();
        drop(session);
        loop {
            // What the window has let go of is freed here. A state's bodies go with it; their
            // meshes are the window's to let go of after that.
            states.retain(|state| std::sync::Arc::strong_count(state) > 1);
            if states.is_empty() {
                meshes.retain(|mesh| std::sync::Arc::strong_count(mesh) > 1);
            }
            if (states.is_empty() && meshes.is_empty()) || began.elapsed() >= HOLD {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
}

/// The Browser, History and other panel content of designs no tab holds any more, closed or
/// replaced in their tab, are let go, so the panels keep room for the designs opened after them
/// (#25366).
pub(crate) fn release_panels(app: &mut SolveApp) {
    let open: Vec<String> = open_sessions(app).into_iter().map(|session| session.document_id.clone()).collect();
    let Some(runtime) = app.panel_runtime.as_mut() else { return };
    if let Err(e) = runtime.release_closed_documents(&open) {
        log::warn!("panels: a closed design's content was not released: {e}");
    }
}

/// What the window keeps about the design's sketches: the view each one opened from, the one
/// it closed at and the component it was opened in. All of it is keyed by feature and view ids,
/// so a design replaced in its tab drops it: the next design's first sketch gets the same ids,
/// and a view left from a sketch never ended would stop that sketch turning to face it (#24377).
pub(crate) fn forget_sketch_views(app: &mut SolveApp) {
    app.sketch_last_views = Default::default();
    app.pre_sketch_cam = None;
    app.pre_extrude_cam = None;
    app.pre_sketch_component = None;
}

/// Parameters and Design Properties hold the text of the design they were opened on, and what is
/// typed in them goes by name into the design shown. So they go with a design replaced in its tab.
pub(crate) fn close_design_windows(app: &mut SolveApp) {
    app.params = None;
    app.design_properties = None;
}

/// A replacement starts a fresh conversation, unless the current chat itself requested it
/// (or a shared-session turn is active or queued across tabs).
pub(crate) fn reset_chat(app: &mut SolveApp) {
    if app.agent_chat.following_document {
        crate::agent_chat::continue_in_document(app);
        return;
    }
    if app.preferences.agent_shared_session {
        let keep_turn = app.agent_chat.has_active_turn()
            || app.agent_chat.state() == crate::agent_chat::State::Busy
            || app.agent_chat.has_queued()
            || !app.agent_chat.pending.is_empty()
            || app.agent_chat.has_held()
            || crate::agent_chat::is_busy_in_background(app);
        app.docs.parked_agent_chat = None;
        if keep_turn {
            return;
        }
        crate::agent_chat::leave_document(app);
        crate::agent_chat::continue_in_document(app);
        return;
    }
    // A chat not asked anything yet (an agent connected at start, say) holds nothing of the old
    // design: it starts over in place, and its agent stays connected.
    if !app.agent_chat.items.iter().any(|i| matches!(i, crate::agent_chat::Item::User { .. })) {
        crate::agent_chat::new_chat(app);
        app.chat_jobs.cancel_all();
        app.agent_chat.input.clear();
        return;
    }
    crate::agent_chat::leave_document(app);
    app.chat_jobs.cancel_all();
    app.agent_chat.swap_document(&mut crate::agent_chat::AgentChat::default());
}

/// Whether `tab` (with design `uid`) is still targeted by an active Assistant turn outside its
/// own slot or by an off-thread sketch refresh.
fn is_tab_busy_elsewhere(app: &SolveApp, tab: u64, uid: u64) -> bool {
    app.agent_chat.is_busy_on_tab(tab) || app.docs.is_other_slot_busy_on_tab(tab) || app.sketch_refreshes.contains_key(&uid)
}

fn release_slot_if_idle(app: &mut SolveApp, idx: usize) {
    if idx == app.docs.active {
        return;
    }
    let Some((tab, uid)) = app.docs.slots.get(idx).and_then(|s| s.as_ref()).map(|s| (s.tab, s.session.uid)) else {
        return;
    };
    let busy_elsewhere = is_tab_busy_elsewhere(app, tab, uid);
    if let Some(slot) = app.docs.slots.get_mut(idx).and_then(Option::as_mut) {
        slot.release_background_forms_if_idle(busy_elsewhere);
    }
}

/// Retry [`solidcraft_engine::Session::release_background_forms`] on background tab `tab` when it
/// becomes idle after an Assistant turn or background job finishes.
pub(crate) fn release_background_forms_for_tab(app: &mut SolveApp, tab: u64) {
    if tab == 0 {
        return;
    }
    let Some(idx) = app
        .docs
        .slots
        .iter()
        .enumerate()
        .find_map(|(idx, slot)| (idx != app.docs.active && slot.as_ref().is_some_and(|s| s.tab == tab)).then_some(idx))
    else {
        return;
    };
    release_slot_if_idle(app, idx);
}

/// Retry [`solidcraft_engine::Session::release_background_forms`] across every parked background
/// tab that is now idle.
pub(crate) fn release_idle_background_forms(app: &mut SolveApp) {
    for idx in 0..app.docs.slots.len() {
        release_slot_if_idle(app, idx);
    }
}

/// Hidden conversations must also stop when AI is disabled or the application quits.
pub(crate) fn disconnect_background_chats(app: &mut SolveApp, wait: bool) {
    if let Some(chat) = app.docs.parked_agent_chat.as_mut() {
        chat.disconnect_document(&mut app.session, wait);
    }
    for slot in app.docs.background_mut() {
        slot.agent_chat.disconnect_document(&mut slot.session, wait);
        slot.jobs.chat_jobs.cancel_all();
    }
    if !wait {
        release_idle_background_forms(app);
    }
}

/// Begin shutting down every hidden conversation concurrently and return join handles to wait on
/// during app exit (#25422).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn disconnect_background_chats_async(app: &mut SolveApp) -> Vec<std::thread::JoinHandle<()>> {
    let mut handles = Vec::new();
    if let Some(chat) = app.docs.parked_agent_chat.as_mut()
        && let Some(handle) = chat.disconnect_document_async(&mut app.session)
    {
        handles.push(handle);
    }
    for slot in app.docs.background_mut() {
        if let Some(handle) = slot.agent_chat.disconnect_document_async(&mut slot.session) {
            handles.push(handle);
        }
        slot.jobs.chat_jobs.cancel_all();
    }
    handles
}

/// Stop only the hidden conversations whose endpoint permission was revoked.
pub(crate) fn disconnect_background_endpoint(app: &mut SolveApp, id: &str) {
    if let Some(chat) = app.docs.parked_agent_chat.as_mut() {
        chat.disconnect_endpoint(&mut app.session, id);
    }
    let mut disconnected = false;
    for slot in app.docs.background_mut() {
        if slot.agent_chat.disconnect_endpoint(&mut slot.session, id) {
            slot.jobs.chat_jobs.cancel_all();
            disconnected = true;
        }
    }
    if disconnected {
        release_idle_background_forms(app);
    }
}

/// Close several tabs: group unsaved designs before closing anything, unless the preference
/// requests the original one-at-a-time prompts (#3055).
pub fn close_many(app: &mut SolveApp, mut tabs: Vec<usize>) {
    if app.file_picker_busy() || app.docs.quitting.is_some() || app.docs.closing.is_some() || app.docs.closing_busy.is_some() {
        return;
    }
    tabs.sort_unstable();
    tabs.dedup();
    tabs.retain(|i| *i < app.docs.count());
    // Don't close even a clean tab before discovering another target is still applying.
    if tabs.iter().any(|&i| cable_applying(app, i)) {
        finish_cable_first(app);
        return;
    }
    app.docs.batch = Some(tabs.clone());
    if !start_group(app, &tabs) {
        batch_step(app);
    }
}

/// Close the next tab of [`close_many`]'s batch, or ask about it when it has unsaved changes.
fn batch_step(app: &mut SolveApp) {
    if app.docs.closing.is_some() || app.docs.closing_busy.is_some() || app.docs.quitting.is_some() {
        return;
    }
    if app.docs.batch.is_none() {
        return;
    }
    // (the design shown first where something is still to come in it, as in [`answer_prompt`]: the tabs after it move up)
    let shown = app.docs.active;
    if crate::weld_wait::pending(app)
        && let Some(tabs) = app.docs.batch.as_mut()
        && tabs.contains(&shown)
    {
        tabs.retain(|i| *i != shown);
        tabs.iter_mut().filter(|i| **i > shown).for_each(|i| *i -= 1);
        app.docs.closing = Some(shown);
        return;
    }
    // The tabs left stay in `batch` while each closes, so the tabs shown on the way know it.
    while let Some(i) = app.docs.batch.as_mut().and_then(Vec::pop) {
        if i >= app.docs.count() {
            continue;
        }
        if dirty(app, i) {
            app.docs.closing = Some(i);
            return;
        }
        close(app, i, true);
    }
    app.docs.batch = None;
    // The tab left in front reads now what it skipped on the way.
    crate::linked_source::update_changed(app);
}

/// Quit this window: confirm its unsaved designs, then set `app.quit_requested` for the host.
/// Cancel, or a Save that didn't save, stays open.
pub fn request_quit(app: &mut SolveApp) {
    if app.file_picker_busy() || app.docs.closing_busy.is_some() {
        return;
    }
    if (0..app.docs.count()).any(|i| cable_applying(app, i)) {
        finish_cable_first(app);
        return;
    }
    // Someone is here to answer: the background programs at work are asked about.
    app.updater.at_quit.unattended = false;
    // A close answered with Save whose save has not begun is given up: its question is asked again, with the others.
    if std::mem::take(&mut app.docs.saving) {
        crate::weld_wait::drop_saves(app);
    }
    if app.docs.quitting.is_none() {
        // Quit replaces a pending tab-close group with this window's complete set. The
        // legacy preference keeps an existing individual question before moving on.
        if app.docs.group.take().is_some() || !app.preferences.save_prompt_one_at_a_time {
            app.docs.closing = None;
            app.docs.busy_close_confirmed = None;
            app.docs.choice = Answer::Save;
        }
        app.docs.quitting = Some(Vec::new());
        app.docs.batch = None;
        if app.docs.closing.is_none() && start_group(app, &(0..app.docs.count()).collect::<Vec<_>>()) {
            return;
        }
    }
    quit_step(app);
}

/// Ask about the next design with unsaved changes, or quit when none is left.
fn quit_step(app: &mut SolveApp) {
    let Some(skip) = app.docs.quitting.clone() else {
        return;
    };
    if app.docs.closing.is_some() || app.docs.closing_busy.is_some() {
        return;
    }
    // (the design shown first where something is still to come in it, as in [`answer_prompt`])
    let first = crate::weld_wait::pending(app).then_some(app.docs.active);
    match first.into_iter().chain(0..app.docs.count()).find(|i| !skip.contains(i) && dirty(app, *i)) {
        Some(i) => {
            switch(app, i);
            app.docs.closing = Some(i);
        }
        None => {
            // Don't Save means discard: no recovery copy is kept for the next launch either,
            // except the one promised when no dialog could save, which first takes the design
            // as it is now. If that cannot be written, nothing is discarded and the app stays.
            for &i in &skip {
                switch(app, i);
                let uid = app.session.uid;
                if !crate::recovery_ui::settle_kept_copy(app, uid) {
                    app.docs.quitting = None;
                    return;
                }
            }
            for i in skip {
                switch(app, i);
                app.take_release();
                app.session.discard_unsaved();
            }
            app.docs.quitting = None;
            app.docs.quit_chosen = true;
            app.quit_requested = true;
            for i in 0..app.docs.count() {
                remember_views(app, i);
            }
            // The next launch reopens the designs saved to a file (#5542).
            let sessions: Vec<&solidcraft_engine::Session> = match app.docs.slots.is_empty() {
                true => vec![&app.session],
                false => app.docs.slots.iter().map(|s| s.as_ref().map_or(&app.session, |d| &d.session)).collect(),
            };
            app.preferences.open_designs = sessions.into_iter().filter_map(|s| s.path.clone()).collect();
        }
    }
}

/// Is any open design unsaved (the web page asks before it is left)?
pub fn any_dirty(app: &SolveApp) -> bool {
    (0..app.docs.count()).any(|i| dirty(app, i))
}

/// Visit each open tab in order, passing `(index, is_active, session, cable_work)`.
pub(crate) fn for_each_session_mut(app: &mut SolveApp, mut f: impl FnMut(usize, bool, &mut Session, CableWork)) {
    let shown = CableWork::of(app.cable_route.as_ref());
    if app.docs.slots.is_empty() {
        f(0, true, &mut app.session, shown);
        return;
    }
    let active = app.docs.active;
    for (i, slot) in app.docs.slots.iter_mut().enumerate() {
        match slot.as_mut() {
            Some(d) => {
                let cable = d.cable_work();
                f(i, i == active, &mut d.session, cable);
            }
            None => f(i, true, &mut app.session, shown),
        }
    }
}

/// Find an open tab's session (active or background) by `(uid, document_id)`.
pub(crate) fn session_by_uid_mut<'a>(app: &'a mut SolveApp, uid: u64, document_id: &str) -> Option<(bool, &'a mut Session)> {
    let owns = |session: &Session| session.uid == uid && session.document_id == document_id;
    if owns(&app.session) {
        Some((true, &mut app.session))
    } else {
        app.docs.background_mut().find(|slot| owns(&slot.session)).map(|slot| (false, &mut slot.session))
    }
}

/// Every open design, in tab order (the shown one in its place): what the web app keeps a copy
/// of in the browser when "keep unsaved work in this browser" is on (#10220).
pub fn open_sessions(app: &SolveApp) -> Vec<&Session> {
    if app.docs.slots.is_empty() {
        return vec![&app.session];
    }
    app.docs.slots.iter().map(|s| s.as_ref().map_or(&app.session, |d| &d.session)).collect()
}

/// Closing tab `i` asks to save first: it has changes, and is not a STEP, IGES or mesh file
/// opened and only looked at (#15111), whose file still holds all of it.
fn dirty(app: &SolveApp, i: usize) -> bool {
    if cable_applying(app, i) {
        return true;
    }
    let asks = |s: &Session| s.is_dirty() && !s.unchanged_import();
    if i == app.docs.active || app.docs.slots.is_empty() {
        // A part drag's release still computing is a change too.
        return app.released.is_some() || asks(&app.session) || crate::weld_wait::pending(app);
    }
    app.docs.slots.get(i).and_then(Option::as_ref).is_some_and(|s| s.jobs.has_release() || asks(&s.session) || slot_pending(app, s))
}

/// A tab's name: the file a saved design was opened or saved as (without its extension), so a
/// Save As shows the new name; an unsaved design, or one renamed since it was saved, shows its
/// design name. The Browser's top row shows the same name (#7267).
///
/// With the `names_from_file` preference off, every tab shows the design's own name, as before.
pub(crate) fn tab_name(app: &SolveApp, session: &Session) -> String {
    if app.preferences.names_from_file { session.save_as_name() } else { session.doc.name.clone() }
}

/// Tab strip index and localized display name for stable tab id `tab`.
pub(crate) fn tab_index_and_name(app: &SolveApp, tab: u64) -> Option<(usize, String)> {
    let index = app.docs.tab_index(tab)?;
    let raw = if index == app.docs.active { tab_name(app, &app.session) } else { tab_name(app, &app.docs.slot(index)?.session) };
    let name = solidcraft_ui_text::Locale::for_language(&app.preferences.language).design_name(&raw);
    Some((index, name))
}

/// A part drag's release and a cable Apply still computing are confirmed changes too.
fn shown_unsaved(app: &SolveApp) -> bool {
    cable_applying(app, app.docs.active) || app.released.is_some() || app.session.is_dirty()
}

/// Tab names (with an unsaved-changes flag), in order.
pub fn tabs_info(app: &SolveApp) -> Vec<(String, bool)> {
    if app.docs.slots.is_empty() {
        return vec![(tab_name(app, &app.session), shown_unsaved(app) || crate::weld_wait::pending(app))];
    }
    app.docs
        .slots
        .iter()
        .map(|s| match s {
            Some(d) => (
                tab_name(app, &d.session),
                d.cable_work() == CableWork::Applying || d.jobs.has_release() || d.session.is_dirty() || slot_pending(app, d),
            ),
            None => (tab_name(app, &app.session), shown_unsaved(app) || crate::weld_wait::pending(app)),
        })
        .collect()
}

/// Cached title inputs, separate from document identity: equal visible titles need no update.
#[derive(Default)]
pub(crate) struct WindowTitle {
    initialized: bool,
    design: Option<(String, String, bool)>,
    /// The kernel the title names: the one the router asks first, when it is not solidcore.
    kernel: Option<String>,
}

impl WindowTitle {
    fn update(&mut self, name: Option<&str>, dirty: bool, language: &str, kernel: Option<&str>) -> Option<String> {
        let unchanged = self.kernel.as_deref() == kernel
            && match (&self.design, name) {
                (None, None) => true,
                (Some((old_name, old_language, old_dirty)), Some(name)) => old_name == name && old_language == language && *old_dirty == dirty,
                _ => false,
            };
        if self.initialized && unchanged {
            return None;
        }
        self.initialized = true;
        self.design = name.map(|name| (name.to_owned(), language.to_owned(), dirty));
        self.kernel = kernel.map(str::to_owned);
        // The kernel the designs are built on, when it is not solidcore (Preferences' Kernel).
        let app = match kernel {
            Some(kernel) => format!("SolidCraft ({kernel})"),
            None => "SolidCraft".into(),
        };
        Some(match name {
            Some(name) => {
                let name = solidcraft_ui_text::Locale::for_language(language).design_name(name);
                format!("{name}{} — {app}", if dirty { " *" } else { "" })
            }
            None => app,
        })
    }
}

/// Derive from the live session after UI actions, including tab switches and asynchronous saves.
/// Embedded applications leave the host's page/window chrome entirely alone.
pub(crate) fn sync_window_title(app: &mut SolveApp, ctx: &egui::Context) {
    if app.embedded || app.embed_editor {
        return;
    }
    // The start page can overlay existing designs; only its untouched launch/last-close
    // session represents no open design. Documents::count includes that placeholder.
    let no_design = app.home.open && app.docs.count() == 1 && active_is_blank(app);
    let child_title = app.view_windows.is_child().then(|| {
        let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
        let window = if app.preferences.clear_view_tabs {
            crate::view_windows::window_name(app, app.view_windows.current_window())
        } else {
            locale.given_name(&app.docs.views.active().name)
        };
        format!("{} · {window}", locale.design_name(&app.session.doc.name))
    });
    let name = child_title.as_deref().or_else(|| (!no_design).then_some(app.session.doc.name.as_str()));
    let kernel = solidcraft_engine::kernel::held_kernel::first();
    if let Some(title) = app.window_title.update(name, shown_unsaved(app), &app.preferences.language, kernel.as_deref()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
    }
}

/// A design open in another tab, as Insert Design offers it (#8570): its name, its file (`None`:
/// not saved yet, so there is nothing to link) and whether it has unsaved changes.
pub(crate) struct OpenDesign {
    pub name: String,
    pub path: Option<String>,
    pub unsaved: bool,
}

/// The designs open in the other tabs, in tab order: none on the shown design's file, and no
/// blank one (an empty new design has nothing to insert).
pub(crate) fn other_designs(app: &SolveApp) -> Vec<OpenDesign> {
    let shown = app.session.path.as_deref();
    app.docs
        .background()
        .filter(|s| s.path.is_some() || !s.doc.features.is_empty())
        .filter(|s| !s.path.as_deref().zip(shown).is_some_and(|(a, b)| same_path(a, b)))
        .map(|s| OpenDesign { name: s.doc.name.clone(), path: s.path.clone(), unsaved: s.is_dirty() })
        .collect()
}

/// Where each tab's design is saved, in `tabs_info`'s order (`None`: not saved yet).
fn tab_paths(app: &SolveApp) -> Vec<Option<String>> {
    if app.docs.slots.is_empty() {
        return vec![app.session.path.clone()];
    }
    app.docs.slots.iter().map(|s| s.as_ref().map_or(&app.session, |d| &d.session).path.clone()).collect()
}

/// Where a tab's design is saved (home shortened to `~`), or that it isn't yet; below, that a
/// saved design has changes not saved yet (`dirty`), which the bullet after a cut name no longer
/// shows (#11408), and what its signature says. The tab puts its full name above when it cuts it
/// short (#5868).
fn tab_place(path: Option<&str>, dirty: bool, security: Option<&str>) -> String {
    let mut place = path.map_or_else(|| solidcraft_ui_text::tr_label("Not saved yet").to_string(), crate::home::friendly_path);
    if dirty && path.is_some() {
        place.push('\n');
        place.push_str(tr!("document.tab_unsaved_changes"));
    }
    if let Some(security) = security {
        place.push('\n');
        place.push_str(security);
    }
    place
}

/// The drawing each tab has open, by id and name, or null.
fn tab_drawings(app: &SolveApp) -> Vec<Value> {
    open_sessions(app)
        .into_iter()
        .map(|session| match session.drawing("ui.documents") {
            Ok(d) => json!({"id": solidcraft_engine::doc::ids::encode(d.id), "name": d.name}),
            Err(_) => Value::Null,
        })
        .collect()
}

/// What a design's signature says, for its tab's tooltip: the last verification when one ran, or
/// that the file carries records that have not been checked in this session.
fn tab_security(app: &SolveApp) -> Vec<Option<String>> {
    open_sessions(app)
        .into_iter()
        .map(|session| {
            if let Some(report) = &session.provenance {
                if session.is_dirty() {
                    return Some(tr!("ui.open_signature_changed").to_string());
                }
                let trusted = report.newest().is_some_and(|record| signer_trusted(app, record));
                return Some(signature_line(report, trusted));
            }
            let signed = session.provenance_chain.as_ref().is_some_and(|chain| !chain.records.is_empty());
            signed.then(|| tr!("ui.open_signature_unverified").to_string())
        })
        .collect()
}

/// Whether a record's key is in the user's trusted-fingerprint list. The embedded user id is not
/// proof of anything; this is the app's one trust decision.
pub(crate) fn signer_trusted(app: &SolveApp, record: &solidcraft_engine::io::ProvenanceRecord) -> bool {
    trusted_fingerprint(&app.preferences.trusted_signing_keys, &record.signer.fingerprint())
}

/// Whether `fingerprint` is one of the comma/space separated fingerprints in `trusted`.
pub(crate) fn trusted_fingerprint(trusted: &str, fingerprint: &str) -> bool {
    let fingerprint = fingerprint.trim();
    if fingerprint.is_empty() {
        return false;
    }
    // Commas/newlines separate entries; spaces inside an entry are ignored, because
    // `gpg --fingerprint` prints a single fingerprint in groups of four.
    trusted
        .split([',', ';', '\n'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| entry.chars().filter(|c| !c.is_whitespace()).collect::<String>())
        .any(|entry| entry.eq_ignore_ascii_case(fingerprint))
}

/// The shield each design tab shows, from the same last check as its tooltip.
fn tab_badges(app: &SolveApp) -> Vec<Option<crate::app_bar::TabBadge>> {
    use crate::app_bar::TabBadge;
    open_sessions(app)
        .into_iter()
        .map(|session| {
            if let Some(report) = &session.provenance {
                if session.is_dirty() {
                    return Some(TabBadge::Signed);
                }
                return Some(match &report.status {
                    solidcraft_engine::io::ProvenanceStatus::Valid => {
                        if report.newest().is_some_and(|record| signer_trusted(app, record)) {
                            TabBadge::Verified
                        } else {
                            TabBadge::Signed
                        }
                    }
                    solidcraft_engine::io::ProvenanceStatus::NotCovered => TabBadge::NotCovered,
                    solidcraft_engine::io::ProvenanceStatus::Invalid(_) => TabBadge::Invalid,
                    solidcraft_engine::io::ProvenanceStatus::Unsupported(_) => TabBadge::Unsupported,
                });
            }
            let signed = session.provenance_chain.as_ref().is_some_and(|chain| !chain.records.is_empty());
            signed.then_some(TabBadge::Signed)
        })
        .collect()
}

/// A verification report as one line for a tab tooltip.
pub(crate) fn signature_line(report: &solidcraft_engine::io::ProvenanceReport, trusted: bool) -> String {
    match &report.status {
        solidcraft_engine::io::ProvenanceStatus::Valid => match (trusted, report.newest()) {
            (true, Some(record)) => {
                let key = signer_name(record);
                tr!("ui.open_signature_valid", key = &key)
            }
            (_, Some(record)) => {
                let fingerprint = record.signer.fingerprint();
                tr!("ui.open_signature_valid_untrusted", key = &fingerprint)
            }
            _ => tr!("ui.open_signature_unverified").to_string(),
        },
        solidcraft_engine::io::ProvenanceStatus::NotCovered => tr!("ui.open_signature_not_covered").to_string(),
        solidcraft_engine::io::ProvenanceStatus::Invalid(why) => tr!("ui.open_signature_invalid", reason = why),
        solidcraft_engine::io::ProvenanceStatus::Unsupported(_) => tr!("ui.open_signature_unsupported").to_string(),
    }
}

/// The name to show for the key that signed a record.
fn signer_name(record: &solidcraft_engine::io::ProvenanceRecord) -> String {
    match &record.signer {
        solidcraft_engine::io::ProvenanceSigner::Ed25519 { key_id, .. } => {
            use std::fmt::Write as _;
            let mut hex = String::with_capacity(16);
            for byte in &key_id[..8] {
                // Writing to a `String` cannot fail.
                let _ = write!(&mut hex, "{byte:02x}");
            }
            hex
        }
        solidcraft_engine::io::ProvenanceSigner::OpenPgp { fingerprint, user_id } => user_id.clone().unwrap_or_else(|| fingerprint.clone()),
    }
}

/// The designs a launch with no file to open reopens: those open at the last quit that still
/// exist, when Preferences › General asks for it (#5542).
pub fn designs_to_reopen(app: &SolveApp) -> Vec<String> {
    if !app.preferences.reopen_designs {
        return Vec::new();
    }
    app.preferences.open_designs.iter().filter(|p| std::path::Path::new(p.as_str()).is_file()).take(MAX_OPEN).cloned().collect()
}

/// What this launch reopens (#5542), with the crash guard applied (#5064): when the recovery
/// folder still holds the marker of a session that died mid-reopen, nothing is reopened this
/// time and the designs it died on come back as the reason, so the app starts usable instead
/// of hanging on the same design every launch. The marker is written here and cleared as each
/// design finishes opening (`file_load`), so a healthy session leaves nothing behind.
pub fn reopen_plan(app: &SolveApp, dir: Option<&std::path::Path>) -> (Vec<String>, Vec<String>) {
    let Some(dir) = dir else {
        return (designs_to_reopen(app), Vec::new());
    };
    let stuck = solidcraft_engine::recovery::stuck_reopen(dir);
    if !stuck.is_empty() {
        solidcraft_engine::recovery::clear_reopen(dir);
        return (Vec::new(), stuck);
    }
    let reopen = designs_to_reopen(app);
    solidcraft_engine::recovery::begin_reopen(dir, &reopen);
    (reopen, Vec::new())
}

/// Refuse a noninteractive close before changing tabs or creating a save prompt.
pub(crate) fn check_close_without_prompt(app: &SolveApp, index: Option<&Value>, force: bool) -> Result<(), String> {
    check_noninteractive_idle(app)?;
    let index = match index {
        None | Some(Value::Null) => app.docs.active,
        Some(value) => value.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or("index must be a nonnegative tab index")?,
    };
    let tabs = tabs_info(app);
    let (name, dirty) = tabs.get(index).ok_or_else(|| format!("no design tab at index {index}"))?;
    if !force && cable_applying(app, index) {
        return Err(tr!(app, "ui.cable.finish_first").to_owned());
    }
    if !force && tab_assistant_busy(app, index) {
        return Err(format!("an assistant is working on `{name}`; stop it or use force: true to close it"));
    }
    if *dirty && !force {
        return Err(format!("design `{name}` has unsaved changes; save it first or use force: true to discard them"));
    }
    Ok(())
}

/// Refuse a `new` or `switch` of [`control`] that would do nothing, which its reply (the list of
/// tabs, as after any call) does not tell apart from one that worked.
pub(crate) fn check_new_or_switch(app: &SolveApp, action: &str, index: Option<&Value>) -> Result<(), String> {
    if !matches!(action, "new" | "switch") {
        return Ok(());
    }
    if app.file_picker_busy() {
        return Err("a file dialog is open: try again".into());
    }
    if action == "new" {
        // A blank design shown is kept as the new one, so it needs no room for another tab.
        return if active_is_blank(app) { Ok(()) } else { tab_room(app) };
    }
    let index = index.and_then(Value::as_u64).ok_or("`switch` needs `index`, a nonnegative tab index")?;
    let count = app.docs.count();
    if usize::try_from(index).is_ok_and(|i| i < count) {
        Ok(())
    } else {
        Err(format!("no design tab at index {index}: {count} open (indices start at 0)"))
    }
}

/// Refuse a noninteractive quit before changing the active tab or creating a save prompt.
pub(crate) fn check_quit_without_prompt(app: &SolveApp, force: bool) -> Result<(), String> {
    check_noninteractive_idle(app)?;
    if !force {
        if (0..app.docs.count()).any(|i| cable_applying(app, i)) {
            return Err(tr!(app, "ui.cable.finish_first").to_owned());
        }
        let names: Vec<String> = tabs_info(app).into_iter().filter(|(_, dirty)| *dirty).map(|(name, _)| format!("`{name}`")).collect();
        if !names.is_empty() {
            return Err(format!("designs with unsaved changes: {}; save them first or use force: true to discard them", names.join(", ")));
        }
    }
    Ok(())
}

/// A programmatic close must not interrupt an in-flight file operation or a person's save prompt.
fn check_noninteractive_idle(app: &SolveApp) -> Result<(), String> {
    if app.file_picker_busy() || app.file_load.busy() || app.docs.save_prompt_busy() {
        return Err("a file is being opened or saved, or designs are being closed: try again".into());
    }
    Ok(())
}

/// The control channel's `ui.documents`: list, `new`, `switch`, `close` (by index; `force`
/// closes without asking), `close_others` (all but `index`), `close_all`, `move` (`from`, `to`)
/// or `quit`; `answer`: save | dont_save | cancel answers "save changes?". `save_indices`
/// sets every tick in a grouped prompt; `save_row` / `discard_row` answer one tab index;
/// `save_prompt` lists the remaining rows and their current tab indices. `open_elsewhere`:
/// read_only | anyway | cancel and `changed_on_disk`: save_copy | overwrite | cancel answer those
/// questions (#5467).
pub fn control(app: &mut SolveApp, p: &Value) -> Value {
    let i = p.get("index").and_then(Value::as_u64).map(|x| x as usize);
    match p.get("action").and_then(Value::as_str) {
        Some("new") => new_design(app),
        Some("switch") => switch(app, i.unwrap_or(app.docs.active)),
        Some("close") => close(app, i.unwrap_or(app.docs.active), p.get("force").and_then(Value::as_bool).unwrap_or(false)),
        Some("close_others") => {
            let keep = i.unwrap_or(app.docs.active);
            close_many(app, (0..app.docs.count()).filter(|k| *k != keep).collect());
        }
        Some("duplicate") => duplicate(app, i.unwrap_or(app.docs.active)),
        Some("close_all") => close_many(app, (0..app.docs.count()).collect()),
        Some("move") => {
            let at = |k: &str| p.get(k).and_then(Value::as_u64).map(|x| x as usize);
            if let (Some(from), Some(to)) = (at("from"), at("to")) {
                move_tab(app, from, to);
            }
        }
        Some("quit") => request_quit(app),
        _ => {}
    }
    if let Some(selected) = p.get("save_indices") {
        let Some(indices) = selected.as_array() else { return json!({"error": "save_indices must be an array of tab indices"}) };
        let Some(group) = app.docs.group.as_mut().filter(|_| !app.docs.saving) else { return json!({"error": "no grouped prompt waiting"}) };
        if indices.len() > MAX_OPEN
            || indices.iter().any(|v| v.as_u64().is_none_or(|i| !group.rows.iter().any(|(row, _)| u64::try_from(*row).ok() == Some(i))))
        {
            return json!({"error": "save_indices must identify designs in the prompt"});
        }
        for (i, checked) in &mut group.rows {
            *checked = indices.iter().any(|v| v.as_u64() == u64::try_from(*i).ok());
        }
    }
    for (key, save) in [("save_row", true), ("discard_row", false)] {
        if let Some(value) = p.get(key) {
            let index = value.as_u64().and_then(|i| usize::try_from(i).ok());
            let Some(index) = index.filter(|i| app.docs.group.as_ref().is_some_and(|g| g.rows.iter().any(|(row, _)| row == i))) else {
                return json!({"error": "row must identify a design in the grouped prompt"});
            };
            answer_row(app, index, save);
        }
    }
    let answer = match p.get("answer").and_then(Value::as_str) {
        Some("save") => Some(Answer::Save),
        Some("dont_save") => Some(Answer::DontSave),
        Some("cancel") => Some(Answer::Cancel),
        _ => None,
    };
    if let Some(a) = answer {
        answer_prompt(app, a);
    }
    use crate::open_elsewhere::{DiskAnswer, LockAnswer, answer_disk, answer_lock};
    match p.get("open_elsewhere").and_then(Value::as_str) {
        Some("read_only") => answer_lock(app, LockAnswer::ReadOnly),
        Some("anyway") => answer_lock(app, LockAnswer::Anyway),
        Some("cancel") => answer_lock(app, LockAnswer::Cancel),
        _ => {}
    }
    match p.get("changed_on_disk").and_then(Value::as_str) {
        Some("save_copy") => answer_disk(app, DiskAnswer::SaveCopy),
        Some("overwrite") => answer_disk(app, DiskAnswer::Overwrite),
        Some("cancel") => answer_disk(app, DiskAnswer::Cancel),
        _ => {}
    }
    crate::open_elsewhere::recheck_shown(app);
    let tabs: Vec<Value> = tabs_info(app)
        .into_iter()
        .zip(tab_drawings(app))
        .map(|((name, dirty), drawing)| json!({"name": name, "dirty": dirty, "drawing": drawing}))
        .collect();
    let save_prompt = app.docs.group.as_ref().map(|group| {
        group
            .rows
            .iter()
            .map(|(index, selected)| {
                let session = if *index == app.docs.active {
                    Some(&app.session)
                } else {
                    app.docs.slots.get(*index).and_then(Option::as_ref).map(|s| &s.session)
                };
                json!({"index": index, "name": session.map(|s| &s.doc.name), "path": session.and_then(|s| s.path.as_ref()), "selected": selected})
            })
            .collect::<Vec<_>>()
    });
    json!({
        "save_prompt": save_prompt,
        "documents": tabs,
        "active": app.docs.active,
        "closing": app.docs.closing,
        "quitting": app.docs.quitting.is_some(),
        "batch": app.docs.batch,
        "read_only": app.session.read_only,
        "open_elsewhere": app.lock_prompts.len(),
        "changed_on_disk": app.disk_prompt,
    })
}

/// Where SolidCraft's tab strip publishes its parts (scripts and scenarios use these names).
const TAB_HANDLES: crate::app_bar::TabHandles<'static> = crate::app_bar::TabHandles {
    tab: "tab:design:",
    close: "tab:close:",
    more: "tab:overflow",
    new: "tab:new",
    rename: "tab:rename",
    menu_row: "tab_menu:",
    more_row: "document:",
    view: "tab:view:",
    view_close: "tab:view_close:",
    view_new: "tab:view_new",
    view_more: "tab:view_more",
    switcher: "tab:switcher",
    view_collapse: "tab:view_collapse",
    file_drop: "tab:file_drop",
};

/// How far below the bar (points) a design tab is released to tear it off: the distance
/// [`crate::new_window::drag_out_is_tear_off`] uses.
const TEAR_OFF_BELOW: f32 = 40.0;

/// The footer of a design's view switcher (option B), under the list of its views.
fn switcher_menu_definition() -> Vec<crate::ui_kit::Item> {
    use crate::design_view_ui::{self, tab_menu_item};
    vec![
        tab_menu_item(design_view_ui::SWITCHER_OPEN, "Open another view", "Ctrl+T", ""),
        design_view_ui::move_to_window_menu(),
        tab_menu_item(design_view_ui::SWITCHER_REOPEN, "Reopen closed view", "Ctrl+Shift+T", ""),
        tab_menu_item(design_view_ui::SWITCHER_AS_TABS, "Show views as tabs", "", ""),
    ]
}

/// A view's name for [`crate::workspace::view_icon_colour`] and [`crate::workspace::view_accent_tab`].
pub(crate) fn kind_word(kind: ViewKind) -> &'static str {
    match kind {
        ViewKind::Model => "Model",
        ViewKind::Sheet => "Sheet",
        ViewKind::Render => "Render",
        ViewKind::Animation => "Animation",
    }
}

/// A view's hover text: "Model 2 · Design workspace · Alt+2" (the key for the first nine views).
fn view_tip(view: &DesignView, place: usize) -> String {
    let workspace = solidcraft_ui_text::tr_by_id(match view.kind {
        ViewKind::Model => "tab_strip.workspace_design",
        ViewKind::Sheet => "tab_strip.workspace_drawing",
        ViewKind::Render => "tab_strip.workspace_render",
        ViewKind::Animation => "tab_strip.workspace_animation",
    });
    if place >= 9 {
        return format!("{} · {workspace}", view.name);
    }
    let key = crate::ui_kit::chord_label(&format!("Alt+{}", place + 1));
    format!("{} · {workspace} · {key}", view.name)
}

/// A view as the strip draws it: its icon in the view's colour (the bar is dark in every theme)
/// and the same colour under it while it is shown.
fn view_tab<'a>(
    view: &'a DesignView,
    sketch_mark: bool,
    active: bool,
    on_screen: bool,
    tip: &'a str,
    to_window: Option<u32>,
    window: Option<&'a crate::view_windows::WindowChoice>,
) -> crate::app_bar::ViewTab<'a> {
    let sketch_mode = sketch_mark && view.editing.is_some();
    let colour =
        if sketch_mode { solidcraft_theme::Tokens::get().sketch_accent } else { crate::workspace::view_icon_colour(kind_word(view.kind), true) };
    crate::app_bar::ViewTab {
        sketch_mode,
        compass: view.kind.can_tile().then_some(view.compass),
        name: &view.name,
        icon: view.kind.key(),
        accent: colour,
        underline: colour,
        state: crate::app_bar::ViewState::Normal,
        active,
        on_screen,
        tip,
        to_window,
        window_name: window.and_then(|window| window.custom_name.as_deref()),
        window_number: window.map(|window| window.number),
    }
}

/// The translated labels of a tab's Rename, Duplicate and Save rows, and the Save As shortcut
/// shown beside it.
struct TabMenuText {
    rename: String,
    duplicate: String,
    save: String,
    save_as: String,
    save_as_key: String,
    close_key: String,
}

/// A tab's menu: rename its design, open a copy of it, save it, save it under another name, close
/// it, the others, or all of them. Save and Save As show their shortcuts on the shown design's tab,
/// where they apply.
fn tab_menu(text: &TabMenuText) -> Vec<crate::ui_kit::Item> {
    use crate::design_view_ui::{tab_menu_item, tab_menu_rules};
    vec![
        tab_menu_item("ui.renameTab", &text.rename, "", ""),
        tab_menu_item("ui.duplicateTab", &text.duplicate, "", ""),
        tab_menu_item("ui.saveTab", &text.save, "Ctrl+S", ""),
        tab_menu_item("ui.saveTabAs", &text.save_as, &text.save_as_key, ""),
        tab_menu_item("ui.closeTab", "ui.close", &text.close_key, ""),
        tab_menu_rules(tab_menu_item("ui.closeOtherTabs", "Close Other Tabs", "", ""), &["needs_others"]),
        tab_menu_item("ui.closeAllTabs", "Close All Tabs", "", ""),
    ]
}

pub(crate) fn strip_view_id(app: &SolveApp, index: usize) -> Option<u64> {
    crate::view_windows::strip_views(app).get(index).map(|(_, view)| view.id)
}

/// The tab strip's dot for a design's Assistant status.
fn tab_agent(status: crate::agent_chat::tab_status::TabStatus) -> crate::app_bar::TabAgentStatus {
    use crate::agent_chat::tab_status::TabStatus;
    match status {
        TabStatus::Waiting(count) => crate::app_bar::TabAgentStatus::Waiting(count),
        TabStatus::Working => crate::app_bar::TabAgentStatus::Working,
        TabStatus::Error => crate::app_bar::TabAgentStatus::Error,
        TabStatus::NeedsAuth => crate::app_bar::TabAgentStatus::NeedsAuth,
        TabStatus::Done => crate::app_bar::TabAgentStatus::Done,
    }
}

/// The document tabs in the application bar, from `x0` to `x1` ([`crate::app_bar::tabs`]): click
/// to switch, × to close, drag to reorder, + for the start page.
pub fn tabs(app: &mut SolveApp, ui: &mut egui::Ui, r: Rect, x0: f32, x1: f32) {
    crate::sketch_view::project(app);
    let owner_key = tab_strip_id(ui.ctx().viewport_id()).with("view_popup_owner");
    let changed = ui.ctx().data_mut(|data| {
        let previous = data.get_temp::<u64>(owner_key);
        data.insert_temp(owner_key, app.session.uid);
        previous.is_some_and(|owner| owner != app.session.uid)
    });
    if changed {
        crate::app_bar::clear_view_popup(ui.ctx(), tab_strip_id(ui.ctx().viewport_id()));
    }
    let child = app.view_windows.is_child();
    let info = if child { vec![(app.session.doc.name.clone(), shown_unsaved(app))] } else { tabs_info(app) };
    let paths = if child { vec![app.session.path.clone()] } else { tab_paths(app) };
    let n = info.len();
    let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let names: Vec<String> = info.iter().map(|(name, _)| locale.design_name(name)).collect();
    let security = if child { vec![None] } else { tab_security(app) };
    let badges = if child { vec![None] } else { tab_badges(app) };
    // What each design's Assistant is doing; a pop-out window's single tab shows none.
    let agents = if child { Vec::new() } else { crate::agent_chat::tab_status::tab_statuses(app) };
    let agent_tips: Vec<String> =
        agents.iter().map(|status| status.map_or_else(String::new, crate::agent_chat::tab_status::tab_status_tip)).collect();
    let places: Vec<String> = info
        .iter()
        .zip(&paths)
        .zip(&security)
        .map(|(((_, dirty), path), security)| tab_place(path.as_deref(), *dirty, security.as_deref()))
        .collect();
    let selected = if child || app.docs.slots.is_empty() { 0 } else { app.docs.active };
    let mut rename = app.menu.rename.take();
    let renaming = renaming_tab_state(rename.as_ref());
    crate::view_windows::remember_strip_order(app);
    let new_tip = tr!(app, "ui.start_page").to_string();
    let menu_text = TabMenuText {
        rename: tr!(app, "ui.rename_design_tab").to_string(),
        duplicate: tr!(app, "ui.duplicate_design_tab").to_string(),
        save: tr!(app, "ui.save").to_string(),
        save_as: format!("{}…", tr!(app, "ui.save_as")),
        save_as_key: crate::keymap::effective(app, "file.save_as").unwrap_or_default(),
        // With several views Ctrl+W closes only the view shown, not the design.
        close_key: if app.docs.views.len() < 2 { "Ctrl+W" } else { crate::design_view_ui::close_design_key(app) }.to_string(),
    };
    let menu = tab_menu(&menu_text);
    let views_as_tabs = child || DesignTabPrefs::from(&app.preferences).views_as_tabs || !app.docs.views.windows().is_empty();
    let current_window = app.view_windows.current_window();
    let design_views: Vec<Vec<_>> = (0..n)
        .map(|design| {
            if design == selected {
                let set = &app.docs.views;
                let tiles = set.tiles().filter(|_| set.is_tiled());
                let strip = crate::view_windows::strip_views(app);
                // The sketch mark on a view tab only tells views apart: with one view, none.
                let sketch_mark = crate::ui_kit::disambiguates(strip.len());
                strip
                    .into_iter()
                    .map(|(window, view)| {
                        let elsewhere = (window != current_window).then_some(window);
                        let active = elsewhere.is_none() && view.id == set.active().id;
                        let on_screen = elsewhere.is_none() && tiles.is_some_and(|tiles| tiles.contains(view.id));
                        (
                            {
                                let mut view = view.clone();
                                if sketch_mark
                                    && view.editing.is_some()
                                    && let Some(name) = crate::sketch_view::name(app, view.id)
                                {
                                    view.name = name;
                                }
                                view
                            },
                            active,
                            on_screen,
                            elsewhere,
                        )
                    })
                    .collect()
            } else {
                views_info(app, design).into_iter().map(|(view, active)| (view, active, false, None)).collect()
            }
        })
        .collect();
    // Local views expose their editor in both the switcher and sub-tab presentations.
    let mut view_edit = app.docs.view_rename.take().filter(|r| !app.home.open && app.docs.views.get(r.view).is_some());
    let view_place = view_edit.as_ref().and_then(|r| design_views.get(selected)?.iter().position(|(view, _, _, _)| view.id == r.view));
    let window_choices = crate::view_windows::window_choices(app);
    let view_tips: Vec<Vec<String>> = design_views
        .iter()
        .map(|views| {
            let mut local_place = 0;
            views
                .iter()
                .map(|(view, _, _, window)| {
                    let other = window.and_then(|id| window_choices.iter().find(|choice| choice.id == id));
                    if let Some(other) = other {
                        tr!(locale, "view_tab.elsewhere", view = &view.name, window = &other.name)
                    } else if window.is_some() {
                        format!("{} · {}", view.name, tr!(app, "multi_window.window_mark"))
                    } else {
                        let tip = view_tip(view, local_place);
                        local_place += 1;
                        tip
                    }
                })
                .collect()
        })
        .collect();
    let view_tabs: Vec<Vec<crate::app_bar::ViewTab>> = design_views
        .iter()
        .zip(&view_tips)
        .map(|(views, tips)| {
            let sketch_mark = crate::ui_kit::disambiguates(views.len());
            views
                .iter()
                .zip(tips)
                .map(|((view, active, on_screen, window), tip)| {
                    let choice = window.and_then(|id| window_choices.iter().find(|choice| choice.id == id));
                    view_tab(view, sketch_mark, *active, *on_screen, tip, *window, choice)
                })
                .collect()
        })
        .collect();
    let more_text = template!("tab_strip.more");
    let sheet_entries = crate::sheet_views::menu_entries(app);
    let mut sheet_rows: Vec<_> = sheet_entries.iter().map(|(id, label)| crate::ui_kit::Item::action(id, label, "")).collect();
    sheet_rows.push(crate::ui_kit::Item::sep());
    sheet_rows.push(crate::ui_kit::Item::action("sheet.new", tr!(app, "sheet_views.new"), "plus"));
    let mut plus_menu: Vec<_> = crate::design_view_ui::plus_menu(solidcraft_theme::is_dark())
        .into_iter()
        .map(|mut row| {
            if row.id == "plus.sheet" {
                row.children = sheet_rows.clone();
            }
            row
        })
        .collect();
    crate::design_view_ui::show_live_keys(app, &mut plus_menu);
    let window_entries = crate::design_view_ui::window_menu_entries(app);
    let window_rows = crate::design_view_ui::window_menu_rows(app, &window_entries);
    let view_menu = crate::design_view_ui::view_menu_rows(app, &window_rows);
    let mut switcher_menu: Vec<_> = switcher_menu_definition()
        .into_iter()
        .filter(|row| row.id != crate::design_view_ui::VIEW_MOVE_TO_WINDOW || crate::view_windows::supports_pop_out(app))
        .map(|mut row| {
            if row.id == crate::design_view_ui::VIEW_MOVE_TO_WINDOW {
                row.children = window_rows.clone();
            }
            row
        })
        .collect();
    crate::design_view_ui::show_live_keys(app, &mut switcher_menu);
    let layout_menu = crate::design_view_ui::layout_menu();
    let view_layout = app.preferences.clear_view_tabs.then(|| crate::design_view_ui::window_layout(app));
    let layout_current = if app.docs.views.is_tiled() {
        match app.docs.views.tiles().and_then(solidcraft_views::Tiles::preset_kind) {
            Some(solidcraft_views::Preset::SideBySide) => "layout.side_by_side",
            Some(solidcraft_views::Preset::Stacked) => "layout.stacked",
            Some(solidcraft_views::Preset::LargeAndTwo) => "layout.large_and_two",
            Some(solidcraft_views::Preset::Grid) => "layout.grid",
            _ => "",
        }
    } else {
        "layout.single"
    };
    let (actions, drop_zones) = {
        let mut strip = crate::app_bar::TabStrip {
            tabs: info
                .iter()
                .zip(&names)
                .zip(&places)
                .zip(&badges)
                .zip(&view_tabs)
                .map(|(((((list_name, dirty), name), place), security), views)| crate::app_bar::DocTab {
                    name,
                    list_name,
                    dirty: *dirty,
                    place,
                    security: *security,
                    views,
                    collapsed: false,
                    agent: None,
                    agent_tip: "",
                })
                .enumerate()
                .map(|(design, tab)| crate::app_bar::DocTab {
                    collapsed: views_collapsed(app, design),
                    agent: agents.get(design).copied().flatten().map(tab_agent),
                    agent_tip: agent_tips.get(design).map_or("", String::as_str),
                    ..tab
                })
                .collect(),
            selected,
            shown_selected: (!app.home.open).then_some(selected),
            title_bar: app.custom_titlebar || app.integrated_titlebar,
            double_click_renames: app.preferences.tab_double_click_renames,
            rename: rename.as_mut().filter(|_| renaming).map(|r| crate::app_bar::TabRename {
                text: &mut r.text,
                focused: &mut r.focused,
                max: MAX_DESIGN_NAME,
            }),
            menu: &menu,
            close_name: tr!("ui.close_tab"),
            close_tip: tr!("ui.close"),
            more_tip: solidcraft_ui_text::tr_label("All open designs"),
            new_tip: &new_tip,
            id: tab_strip_id(ui.ctx().viewport_id()),
            handles: TAB_HANDLES,
            views_as_tabs,
            switcher_always: DesignTabPrefs::from(&app.preferences).switcher_always(),
            clear_view_tabs: app.preferences.clear_view_tabs,
            pop_out: child,
            view_text: crate::app_bar::ViewText {
                close_view: solidcraft_ui_text::tr_label("Close view"),
                close_design: solidcraft_ui_text::tr_label("Close design"),
                new_view: solidcraft_ui_text::tr_label("Open another view"),
                more: more_text,
                switch_view: tr!("tab_strip.switch_view"),
                collapse_views: tr!("tab_strip.collapse_views"),
                expand_views: tr!("tab_strip.expand_views"),
            },
            view_menu: &view_menu,
            view_right_row: crate::design_view_ui::VIEW_CLOSE_RIGHT,
            view_rename_row: crate::design_view_ui::VIEW_RENAME,
            view_rename: view_edit
                .as_mut()
                .zip(view_place)
                .map(|(r, place)| (place, crate::app_bar::TabRename { text: &mut r.text, focused: &mut r.focused, max: solidcraft_views::MAX_NAME })),
            plus_menu: &plus_menu,
            layout_menu: &layout_menu,
            view_layout: view_layout.as_ref(),
            layout_current,
            layout_tip: solidcraft_ui_text::tr_label("Show views together"),
            layout_fill: app.docs.layout_fill.key(),
            layout_fill_heading: solidcraft_ui_text::tr_label("Empty cells show"),
            switcher_menu: &switcher_menu,
            tear_off_below: TEAR_OFF_BELOW,
        };
        if child {
            let width = crate::app_bar::preferred_pill_width(ui, &strip);
            let key = strip.id.with("preferred_width");
            let changed = ui.ctx().data_mut(|data| {
                let previous = data.get_temp::<f32>(key);
                data.insert_temp(key, width);
                previous != Some(width)
            });
            if changed {
                ui.ctx().request_repaint();
            }
        }
        let linked = crate::view_window_drag::hovered_view(app)
            .and_then(|id| design_views.get(selected)?.iter().position(|(view, _, _, window)| view.id == id && window.is_none()));
        let detached = design_views.get(selected).and_then(|views| {
            views.iter().position(|(view, _, _, window)| window.is_none() && crate::view_window_drag::unanchored(app, ui.ctx(), view.id))
        });
        ui.ctx().data_mut(|data| {
            let detached_key = strip.id.with("unanchored_view");
            if let Some(detached) = detached {
                data.insert_temp(detached_key, detached);
            } else {
                data.remove::<usize>(detached_key);
            }
            let key = strip.id.with("linked_view_hover");
            if let Some(linked) = linked {
                data.insert_temp(key, linked);
            } else {
                data.remove::<usize>(key);
            }
        });
        crate::app_bar::tabs_with_view_drop_zones(ui, &mut strip, r, x0, x1)
    };
    let drop_zones = drop_zones
        .into_iter()
        .filter_map(|zone| {
            let tab = if child || zone.document == selected { app.docs.current_tab() } else { app.docs.slots.get(zone.document)?.as_ref()?.tab };
            let count = design_views.get(zone.document)?.iter().filter(|(_, _, _, window)| window.is_none()).count();
            Some((tab, count, zone))
        })
        .collect();
    // The id outside `data`: a context lock taken inside another can freeze the window (#21091).
    let hover_id = tab_strip_id(ui.ctx().viewport_id()).with("view_hover");
    let hovered = ui.ctx().data(|data| data.get_temp::<usize>(hover_id)).and_then(|view| strip_view_id(app, view));
    crate::view_window_drag::hover(app, ui.ctx(), hovered);
    let drag_continues = !app.file_load_holds() && actions.iter().any(|action| matches!(action, crate::app_bar::TabAction::DockView { .. }));
    crate::view_window_drag::record(app, ui.ctx(), drop_zones, drag_continues);
    // The name typed into the selected tab: kept when it changed and isn't blank, given up on
    // Escape, still being edited otherwise.
    let mut kept = None;
    for action in &actions {
        match action {
            crate::app_bar::TabAction::RenameDone => kept = Some(true),
            crate::app_bar::TabAction::RenameCancelled => kept = Some(false),
            _ => {}
        }
    }
    match (kept, rename) {
        (Some(true), Some(mut done)) => {
            // A refused name keeps the field open, focused with the name selected; the status
            // line says why (a name another component has takes a number, which can make it too
            // long).
            if names.get(selected).is_some_and(|shown| done.text.trim() != shown.trim()) && crate::context_menu::commit_rename(app, &done).is_err() {
                done.focused = false;
                app.menu.rename = Some(done);
            }
        }
        (Some(false), _) | (_, None) => {}
        (None, Some(editing)) => app.menu.rename = Some(editing),
    }
    // The same for the name typed into a view: kept on Enter, given up on Escape, else still typed.
    let view_kept = actions.iter().find_map(|a| match a {
        crate::app_bar::TabAction::ViewRenameDone { .. } => Some(true),
        crate::app_bar::TabAction::ViewRenameCancelled => Some(false),
        _ => None,
    });
    match (view_kept, view_edit) {
        // A refused name (control characters pasted in) keeps the field open with the name
        // selected, as the tab does; a blank one gives up, as it does for the tab.
        (Some(true), Some(mut done)) => {
            if !done.text.trim().is_empty() && !view_rename(app, done.view, &done.text) {
                let why = tr!(app, "tab_strip.view_name_refused").to_string();
                app.set_status(why, true);
                done.focused = false;
                app.docs.view_rename = Some(done);
            }
        }
        (None, Some(editing)) => app.docs.view_rename = Some(editing),
        _ => {}
    }
    // A file loading into the window keeps the tabs as they are (dragging still moves it).
    let idle = !app.file_load_holds();
    let (mut shut, mut pick, mut many, mut dropped, mut renamed, mut copied, mut saved) = (None, None, None, None, None, None, None);
    let mut window_drop = false;
    for action in actions {
        match action {
            crate::app_bar::TabAction::Select(i) => pick = Some(i),
            crate::app_bar::TabAction::Close(i) => shut = Some(i),
            crate::app_bar::TabAction::Menu { tab, id } => match id.as_str() {
                "ui.renameTab" => renamed = Some(tab),
                "ui.duplicateTab" => copied = Some(tab),
                "ui.saveTab" => saved = Some((tab, false)),
                "ui.saveTabAs" => saved = Some((tab, true)),
                "ui.closeTab" => shut = Some(tab),
                "ui.closeOtherTabs" => many = Some((0..n).filter(|k| *k != tab).collect::<Vec<_>>()),
                "ui.closeAllTabs" => many = Some((0..n).collect()),
                _ => {}
            },
            crate::app_bar::TabAction::Reorder { from, to } => dropped = Some((from, to)),
            crate::app_bar::TabAction::StartRename { tab, rect } => {
                if let Some((name, _)) = info.get(tab) {
                    start_tab_rename(app, name, rect);
                }
            }
            crate::app_bar::TabAction::Maximize => crate::titlebar::toggle_maximize(ui.ctx()),
            crate::app_bar::TabAction::New => {
                if idle {
                    open_home(app);
                }
            }
            crate::app_bar::TabAction::RenameDone
            | crate::app_bar::TabAction::RenameCancelled
            | crate::app_bar::TabAction::ViewRenameDone { .. }
            | crate::app_bar::TabAction::ViewRenameCancelled => {}
            crate::app_bar::TabAction::DockView { view, origin, pointer, released } if idle => {
                if let Some(id) = strip_view_id(app, view) {
                    crate::view_window_drag::route(app, ui.ctx(), id, origin, pointer, released);
                    window_drop = true;
                }
            }
            crate::app_bar::TabAction::LiftView { view, origin } if idle => {
                if let Some(id) = strip_view_id(app, view) {
                    crate::view_window_drag::lift(app, ui.ctx(), id, origin);
                }
            }
            crate::app_bar::TabAction::ReorderView { .. } if window_drop => {}
            view_action => {
                if idle {
                    crate::design_view_ui::handle(app, ui.ctx(), view_action);
                }
            }
        }
    }
    crate::view_setups_ui::show(app, ui.ctx());
    crate::view_window_drag::keyboard(app, ui.ctx());
    match (shut, pick) {
        _ if !idle => {}
        _ if many.is_some() => close_many(app, many.unwrap_or_default()),
        (Some(i), _) => close(app, i, false),
        (None, Some(i)) => switch(app, i),
        (None, None) => {
            if let Some((from, to)) = dropped {
                move_tab(app, from, to);
            }
        }
    }
    if let Some(tab) = copied.filter(|_| idle) {
        duplicate(app, tab);
    }
    if let Some((tab, as_new)) = saved.filter(|_| idle) {
        save_tab(app, tab, as_new);
    }
    // Rename from the menu: the design's tab is shown first (over the start page too), so its
    // name is edited in place.
    if let Some(tab) = renamed.filter(|_| idle) {
        if tab != selected || app.home.open {
            switch(app, tab);
        }
        let shown = if app.docs.slots.is_empty() { 0 } else { app.docs.active };
        if let Some((name, _)) = info.get(tab).filter(|_| shown == tab && !app.home.open) {
            start_tab_rename(app, name, Rect::ZERO);
        }
    }
}

/// Save design `i` from its tab's menu, as File › Save does (`as_new`: as File › Save As does).
/// Another tab's design is shown first, as the "save changes?" prompt does before it saves one,
/// so a question Save asks (where to save a new design, a read-only or changed file) is about the
/// design in view.
fn save_tab(app: &mut SolveApp, i: usize, as_new: bool) {
    if app.file_picker_busy() || i >= app.docs.count() || app.docs.group.is_some() || app.docs.closing_busy.is_some() {
        return;
    }
    let shown = if app.docs.slots.is_empty() { 0 } else { app.docs.active };
    if cable_applying(app, shown) || cable_applying(app, i) {
        finish_cable_first(app);
        return;
    }
    if i != shown || app.home.open {
        switch(app, i);
    }
    if as_new {
        crate::toolbar::save_as(app);
    } else {
        crate::toolbar::save(app);
    }
}

/// Open a copy of design `i` in a new tab right after it, and show the copy: its design as it
/// is now (unsaved changes, parameters, components and what is hidden included), named
/// "<name> copy", with the same view. The copy has no file yet, so it counts as unsaved and
/// closing it asks first. Its evaluated model goes with it when it is current, so a large design
/// is not evaluated again; otherwise the copy is evaluated as an opened file is.
pub fn duplicate(app: &mut SolveApp, i: usize) {
    // A pending close, quit, batch or group save holds tab numbers that a new tab would shift.
    if app.file_picker_busy() || i >= app.docs.count() || app.docs.save_prompt_busy() || app.docs.group.is_some() {
        return;
    }
    let shown = if app.docs.slots.is_empty() { 0 } else { app.docs.active };
    if i != shown || app.home.open {
        switch(app, i);
    }
    let source = &app.session;
    let mut doc = (*source.doc).clone();
    let saved = source.model.saved(&source.doc);
    doc.set_visibility(source.visibility.clone());
    doc.name = tr!("document.copy_name", name = &doc.name);
    let mut copy = Session::opened_validating(doc, saved.as_ref(), source.validation());
    copy.mark_unsaved();
    let cam = app.cam;
    if let Err(e) = open_tab(app, copy) {
        app.set_status(e, true);
        return;
    }
    app.cancel_view_animation();
    app.cam = cam;
}

/// Files dropped on the tab bar open, each as a design in a new tab, at the place the bar marked
/// (a CAD, mesh, drawing or point cloud file as a new design holding it, never inserted into the
/// design shown). Called before the app's own drop handling, so those taken are not opened twice.
/// The pointer is where it was last seen, as for the agent chat's drops.
#[cfg(not(target_arch = "wasm32"))]
pub fn take_file_drops(app: &mut SolveApp, ctx: &egui::Context) {
    if ctx.input(|i| i.raw.dropped_files.is_empty()) {
        return;
    }
    let pointer = ctx.input(|i| i.pointer.latest_pos());
    let Some(at) = crate::app_bar::file_drop_place(ctx, tab_strip_id(ctx.viewport_id()), pointer) else { return };
    let files = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
    open_files_at(app, files.iter().map(|f| f.path().to_string_lossy().to_string()), at);
}

/// Open each of `paths` as a design in a new tab, the first at place `at`, the others after it in
/// their order. A file already open shows its tab instead; one that can't be read says why.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_files_at(app: &mut SolveApp, paths: impl Iterator<Item = String>, at: usize) {
    let mut at = at;
    for path in paths.filter(|p| !p.is_empty()) {
        // The Verify preference checks a design opened this way too, as File > Open does.
        let mut request = crate::file_load::open_request(app, &path);
        request.new_tab_at = Some(at);
        at = at.saturating_add(1);
        let _ = crate::file_load::begin_request(app, request);
    }
}

/// The longest name a design takes (as `component.rename` accepts).
const MAX_DESIGN_NAME: usize = 128;

fn renaming_tab_state(rename: Option<&crate::context_menu::Rename>) -> bool {
    rename.is_some_and(|r| r.inline && matches!(r.what, crate::context_menu::RenameWhat::Component(0)))
}

/// Starts editing the selected design's name in its tab, with the name as shown selected.
fn start_tab_rename(app: &mut SolveApp, name: &str, tab: Rect) {
    let text = solidcraft_ui_text::Locale::for_language(&app.preferences.language).design_name(name);
    app.menu.rename = Some(crate::context_menu::Rename {
        what: crate::context_menu::RenameWhat::Component(0),
        text,
        at: tab.left_bottom(),
        focused: false,
        inline: true,
        inline_id: None,
        session: app.session.uid,
    });
}

/// What "save changes?" was answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    #[default]
    Save,
    DontSave,
    Cancel,
}

/// File > Revert to Saved: read the active design again from the file it was opened or saved as.
/// With unsaved changes it asks first ([`revert_prompt`]), as they cannot be undone afterwards.
pub fn revert(app: &mut SolveApp) {
    if app.session.path.is_none() {
        return;
    }
    // With no committed edits yet, Revert would force-close the tab without asking.
    if cable_applying(app, app.docs.active) {
        return finish_cable_first(app);
    }
    if app.session.is_dirty() || crate::weld_wait::pending(app) {
        app.docs.reverting = true;
        app.docs.reverting_tab = app.docs.active_tab();
    } else {
        revert_now(app);
    }
}

/// Close the active tab without asking and open its file again in its place. The file is checked
/// first, so a missing or unreadable one leaves the tab and its changes where they were.
fn revert_now(app: &mut SolveApp) {
    app.docs.reverting = false;
    let Some(path) = app.session.path.clone() else { return };
    if app.docs.group.is_some() || app.docs.save_prompt_busy() {
        return;
    }
    if let Err(e) = solidcraft_engine::io::vfs::check(&path) {
        app.set_status(e.to_string(), true);
        return;
    }
    if !solidcraft_engine::io::vfs::is_file(&path) {
        app.set_localized_status(tr!(app, "file.revert_missing", path = &path), true);
        return;
    }
    // Read again: a file read-only on disk is seen as it is now, and the design keeps the reason.
    let read_only = app.session.read_only && !app.session.read_only_on_disk;
    let active = app.docs.active;
    close(app, active, true);
    if read_only {
        app.open_path_async_with_options(&path, serde_json::json!({"read_only": true}));
    } else {
        app.open_path_async(&path);
    }
}

/// The question File > Revert to Saved asks when the design has unsaved changes.
fn revert_prompt(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.docs.reverting {
        return;
    }
    // Another design came up (a file opened from Finder or by a second launch): the card asked
    // about the one before, so it goes, and "Revert" cannot drop the newcomer's changes.
    if app.docs.active_tab() != app.docs.reverting_tab {
        app.docs.reverting = false;
        return;
    }
    let name = tabs_info(app).get(app.docs.active).map(|x| x.0.clone()).unwrap_or_default();
    let question = tr!("document.revert_changes", name = &crate::i18n::tr_design_name(&name));
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_revert_prompt"), "status_warning", tr!("ui.revert_question"))
        .tone(ui_kit::Tone::Warning)
        .actions(tr!("ui.revert"), tr!("ui.cancel"), None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &question, ui_kit::Text::Report("question", false));
        });
    match action {
        ui_kit::Action::Ok => revert_now(app),
        ui_kit::Action::Cancel => app.docs.reverting = false,
        _ if closed => app.docs.reverting = false,
        _ => {}
    }
}

/// Confirmation modal shown before closing a tab whose assistant has an active task.
fn busy_close_prompt(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let Some(i) = app.docs.closing_busy else {
        return false;
    };
    if i >= app.docs.count() {
        app.docs.closing_busy = None;
        app.docs.busy_close_confirmed = None;
        return false;
    }
    let name = tabs_info(app).get(i).map(|x| x.0.clone()).unwrap_or_default();
    let name_display = crate::i18n::tr_design_name(&name);
    let body = tr!("document.assistant_busy_detail", name = &name_display);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_close_busy_prompt"), "status_warning", tr!("document.assistant_busy_title"))
        .tone(ui_kit::Tone::Warning)
        .actions(tr!("document.assistant_busy_stop_and_close"), tr!("document.assistant_busy_keep_open"), None)
        .selected(ui_kit::Action::Cancel)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &body, ui_kit::Text::Report("busy_close", false));
        });
    let mut stop_and_close = matches!(action, ui_kit::Action::Ok);
    let mut keep_open = matches!(action, ui_kit::Action::Cancel) || closed;
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        keep_open = true;
        stop_and_close = false;
        app.esc_handled = true;
    }
    if keep_open {
        app.docs.closing_busy = None;
        app.docs.busy_close_confirmed = None;
    } else if stop_and_close {
        let tab_id = tab_id_mut(app, i);
        app.docs.busy_close_confirmed = Some(tab_id);
        app.docs.closing_busy = None;
        close(app, i, false);
        ctx.request_repaint();
    }
    true
}

/// The "save changes?" prompt for a tab being closed, or for each unsaved design when quitting.
pub fn prompt(app: &mut SolveApp, ctx: &egui::Context) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    revert_prompt(app, ctx);
    if busy_close_prompt(app, ctx) {
        return;
    }
    quit_step(app);
    // Saved, it asks the Capture Position question first (#9736): that question is the one to
    // answer meanwhile, not this one again. Nor while the save it was answered with waits for a weld's bead.
    if app.tree.capture_prompt.is_some() || (app.docs.saving && crate::weld_wait::save_waits(app)) {
        return;
    }
    let Some(i) = app.docs.closing else { return };
    let name = tabs_info(app).get(i).map(|x| x.0.clone()).unwrap_or_default();
    let name_display = crate::i18n::tr_design_name(&name);
    let mut answer: Option<Answer> = None;
    // The original single-design prompt keeps its arrow-key choice. The grouped prompt
    // always gives Save Selected on Enter.
    let order = [Answer::DontSave, Answer::Cancel, Answer::Save];
    let (left, right, enter) = ctx.input_mut(|x| {
        (
            x.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft),
            x.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight),
            x.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
        )
    });
    let at = order.iter().position(|a| *a == app.docs.choice).unwrap_or(order.len() - 1);
    let at = if left {
        at.saturating_sub(1)
    } else if right {
        (at + 1).min(order.len() - 1)
    } else {
        at
    };
    let choice = if app.docs.group.is_some() { Answer::Save } else { order.get(at).copied().unwrap_or_default() };
    app.docs.choice = choice;
    if enter {
        answer = Some(choice);
    }
    let grouped = app.docs.group.is_some();
    let title = if let Some(group) = &app.docs.group {
        tr!("document.save_many", n = &group.rows.len().to_string())
    } else {
        tr!("document.save_changes", name = &name_display)
    };
    let detail = if grouped { String::new() } else { crate::design_view_ui::closing_detail(view_counts(app).get(i).copied().unwrap_or(1)) };
    let save_label = if grouped { tr!("document.save_selected") } else { tr!("ui.save") };
    let mut show_tab = None;
    let mut row_action = None;
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_close_prompt"), "status_warning", &title)
        .tone(ui_kit::Tone::Warning)
        .actions(save_label, tr!("ui.cancel"), Some(tr!("ui.don_t_save")))
        .secondary_left()
        .detail(&detail)
        .selected(match choice {
            Answer::Save => ui_kit::Action::Ok,
            Answer::DontSave => ui_kit::Action::Apply,
            Answer::Cancel => ui_kit::Action::Cancel,
        })
        .show(ctx, true, |ui| {
            if let Some(group) = app.docs.group.as_mut() {
                let t = solidcraft_theme::Tokens::get();
                // Each row leads with the design's picture, as Home shows it (#28477), so
                // several "Untitled" designs can be told apart.
                let picture = egui::vec2(t.control_height * 2.0 * 4.0 / 3.0, t.control_height * 2.0);
                let SaveGroup { rows, previews, .. } = group;
                // One picture a frame: the prompt opens at once, and a large design holds up
                // one frame, not the whole list.
                if let Some(index) = rows.iter().map(|(index, _)| *index).find(|index| !previews.iter().any(|(row, _)| row == index)) {
                    let session = if index == app.docs.active {
                        Some(&app.session)
                    } else {
                        app.docs.slots.get(index).and_then(Option::as_ref).map(|s| &s.session)
                    };
                    let image = session.and_then(crate::home::thumbnail);
                    previews.push((index, image.map(|image| crate::ui_kit::PreviewTextures::load(ctx, &format!("save_many:{index}"), image))));
                    ctx.request_repaint();
                }
                let row_height = picture.y.max(t.control_height + t.font_small + t.space_8) + t.space_8;
                let chrome = t.form_close_size + t.form_footer_height + t.space_24 * 3.0;
                let height = (row_height * 8.0).min((ctx.content_rect().height() - chrome).max(t.control_height));
                let list = egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                    for (index, checked) in rows.iter_mut() {
                        let session = if *index == app.docs.active {
                            Some(&app.session)
                        } else {
                            app.docs.slots.get(*index).and_then(Option::as_ref).map(|s| &s.session)
                        };
                        if let Some(session) = session {
                            ui.push_id(*index, |ui| {
                                ui.horizontal_top(|ui| {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                        ui.spacing_mut().item_spacing.x = t.space_8;
                                        for (key, save) in [("document.discard_row", false), ("document.save_row", true)] {
                                            let button = ui_kit::button(ui, solidcraft_ui_text::tr_by_id(key), ui_kit::Button::Small);
                                            let action = if save { "save" } else { "discard" };
                                            crate::scenario::publish_target(&format!("save_many:{action}:{index}"), button.rect);
                                            if button.clicked() {
                                                row_action = Some((*index, save));
                                            }
                                        }
                                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                                            let tick = ui_kit::checkbox(ui, "", checked);
                                            tick.widget_info(|| {
                                                egui::WidgetInfo::selected(
                                                    egui::Role::CheckBox,
                                                    ui.is_enabled(),
                                                    *checked,
                                                    crate::i18n::tr_design_name(&session.doc.name),
                                                )
                                            });
                                            crate::scenario::publish_target(&format!("save_many:tick:{index}"), tick.rect);
                                            let (frame, hover) = ui.allocate_exact_size(picture, egui::Sense::hover());
                                            let art = previews
                                                .iter()
                                                .find(|(row, _)| row == index)
                                                .and_then(|(_, made)| made.as_ref())
                                                .map(|made| made.art());
                                            ui_kit::file_preview(ui, hover.id.with("preview"), frame, art, hover.hovered(), 1.0);
                                            crate::scenario::publish_rect(&format!("save_many:preview:{index}"), frame);
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 0.0;
                                                ui.spacing_mut().button_padding.x = 0.0;
                                                let name = ui_kit::button(ui, crate::i18n::tr_design_name(&session.doc.name), ui_kit::Button::Ghost);
                                                crate::scenario::publish_target(&format!("save_many:name:{index}"), name.rect);
                                                if name.clicked() {
                                                    show_tab = Some(*index);
                                                }
                                                let shown =
                                                    session.path.as_deref().map_or_else(|| tr!("document.not_saved_yet"), crate::display_user_path);
                                                let path = ui_kit::text(ui, shown, ui_kit::Text::Note("save_path"));
                                                crate::scenario::publish_rect(&format!("save_many:path:{index}"), path.rect);
                                            });
                                        });
                                    });
                                });
                            });
                            ui.add_space(t.space_8);
                        }
                    }
                });
                crate::scenario::publish_rect("save_many:list", list.inner_rect);
            } else {
                ui_kit::text(ui, &tr!("document.unsaved_changes", name = &name_display), ui_kit::Text::Report("unsaved", false));
            }
        });
    if let Some((index, save)) = row_action {
        answer_row(app, index, save);
        return;
    }
    if let Some(index) = show_tab {
        if cable_applying(app, app.docs.active) {
            finish_cable_first(app);
        } else {
            switch(app, index);
        }
    }
    answer = match action {
        ui_kit::Action::Ok => Some(Answer::Save),
        ui_kit::Action::Apply => Some(Answer::DontSave),
        ui_kit::Action::Cancel => Some(Answer::Cancel),
        ui_kit::Action::None if closed => Some(Answer::Cancel),
        ui_kit::Action::None => answer,
    };
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        answer = Some(Answer::Cancel);
        app.esc_handled = true;
    }
    if let Some(a) = answer {
        answer_prompt(app, a);
    }
}

/// Act on the "save changes?" answer (also the control channel's `ui.documents {answer}`).
pub fn answer_prompt(app: &mut SolveApp, answer: Answer) {
    if app.file_picker_busy() || app.tree.capture_prompt.is_some() {
        return;
    }
    // Answered Save already, which waits for a weld's bead: only Cancel is still an answer.
    if app.docs.saving && crate::weld_wait::save_waits(app) {
        if answer != Answer::Cancel {
            return;
        }
        crate::weld_wait::drop_saves(app);
        app.docs.saving = false;
    }
    let Some(i) = app.docs.closing else { return };
    // A Delete of the design shown still asks: its question is answered first, nothing is saved or closed without it.
    let shown = app.docs.active;
    let saves_shown = app.docs.group.as_ref().map_or(i == shown, |g| g.rows.iter().any(|(row, ticked)| *ticked && *row == shown));
    let asked = answer == Answer::Save && saves_shown && crate::weld_wait::delete_asked(app);
    let answer = if asked { Answer::Cancel } else { answer };
    app.docs.choice = Answer::Save;
    if app.docs.group.is_some() {
        match answer {
            Answer::Save => {
                // (the design shown first where something is still to come in it: leaving its tab cancels a feature
                // being computed)
                let first = crate::weld_wait::pending(app).then_some(app.docs.active);
                if let Some(group) = app.docs.group.as_mut() {
                    group.pending = group.rows.iter().rev().filter(|(_, checked)| *checked).map(|(i, _)| *i).collect();
                    group.pending.sort_by_key(|i| Some(*i) == first);
                }
                save_group_next(app);
                return;
            }
            Answer::DontSave => {
                if let Some(group) = app.docs.group.as_mut() {
                    group.rows.iter_mut().for_each(|(_, ticked)| *ticked = false);
                }
                group_saved(app);
                return;
            }
            Answer::Cancel => {
                app.docs.group = None;
            }
        }
    }
    match answer {
        Answer::Save => save_to_close(app, i),
        Answer::DontSave => {
            if let Some(skip) = app.docs.quitting.as_mut() {
                skip.push(i);
                app.docs.closing = None;
                app.docs.busy_close_confirmed = None;
            } else {
                close(app, i, true);
            }
        }
        Answer::Cancel => {
            app.docs.closing = None;
            app.docs.busy_close_confirmed = None;
            app.docs.quitting = None;
            app.docs.batch = None;
            // The tab left in front was shown on the way without reading what it missed.
            crate::linked_source::update_changed(app);
        }
    }
    quit_step(app);
    batch_step(app);
}

/// Whether a tab is waiting for its save before closing.
pub(crate) fn saving_to_close(app: &SolveApp) -> bool {
    app.docs.saving
}

/// A refused Save As can also be the answer to a disk conflict during Save and Close.
/// No picker will call us back; don't leave a later save to close this tab.
pub(crate) fn cancel_close_for_cable(app: &mut SolveApp) {
    app.docs.saving = false;
    answer_prompt(app, Answer::Cancel);
    finish_cable_first(app);
}

/// The save a closing tab waited for was cancelled before it began, or the tab left: nothing is closed.
pub(crate) fn save_dropped(app: &mut SolveApp) {
    if std::mem::take(&mut app.docs.saving) {
        answer_prompt(app, Answer::Cancel);
    }
}

/// Resume Close/Quit only after Save As has answered and the write succeeded.
pub(crate) fn saved_for_close(app: &mut SolveApp) {
    // Save asks the Capture Position question first while a move isn't captured (#9736): the
    // close waits for its answer. It waits for a save that waits for a weld's bead too.
    if app.tree.capture_prompt.is_some() || crate::weld_wait::save_waits(app) {
        return;
    }
    if !std::mem::take(&mut app.docs.saving) {
        return;
    }
    let Some(asked) = app.docs.closing else { return };
    // Another tab may be shown by now: a request opened it while the save was written.
    // Don't close the saved tab over a later Apply or switch away from one in front.
    if cable_applying(app, app.docs.active) || cable_applying(app, asked) {
        return cancel_close_for_cable(app);
    }
    let saved = match app.docs.slot(asked) {
        Some(slot) => !slot.session.is_dirty(),
        // (a save refused while a move waits saved nothing, though the design itself has no change yet)
        None => !app.session.is_dirty() && !crate::weld_wait::pending(app),
    };
    let row_save = app.docs.group.as_mut().and_then(|g| g.saving_row.take());
    if let Some((previous, closing)) = row_save {
        if saved {
            close_group_row(app, asked);
        } else {
            switch(app, previous);
            app.docs.closing = Some(closing);
        }
        return;
    }
    if app.docs.group.is_some() {
        if saved {
            save_group_next(app);
        } else {
            answer_prompt(app, Answer::Cancel);
        }
        return;
    }
    app.docs.closing = None;
    app.docs.busy_close_confirmed = None;
    if app.docs.quitting.is_some() {
        if !saved {
            app.docs.quitting = None;
            crate::linked_source::update_changed(app);
        }
    } else if saved {
        close(app, asked, true);
    } else {
        // Save As cancelled: the tabs not closed yet stay, the one in front reads what it missed.
        app.docs.batch = None;
        crate::linked_source::update_changed(app);
    }
    quit_step(app);
    batch_step(app);
}

/// Files in any open tab, including linked parts, must not disappear underneath it.
pub(crate) fn uses_file(app: &SolveApp, path: &str) -> bool {
    solidcraft_engine::session_uses_file(&app.session, path)
        || app.docs.slots.iter().flatten().any(|slot| solidcraft_engine::session_uses_file(&slot.session, path))
}

/// The last measured width of a pop-out's complete view strip, before labels collapse.
/// Until the first layout, reserve all available space for the views.
pub(crate) fn preferred_tab_width(ctx: &egui::Context) -> f32 {
    let id = tab_strip_id(ctx.viewport_id()).with("preferred_width");
    ctx.data(|data| data.get_temp::<f32>(id)).unwrap_or(f32::INFINITY)
}

/// Where SolidCraft's document tab strip keeps its state.
pub(crate) fn tab_strip_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("sc_doc_tabs", viewport))
}

/// Whether the document tab strip's list of every open design is open.
pub fn tab_list_open(ctx: &egui::Context) -> bool {
    crate::app_bar::tab_list_open(ctx, tab_strip_id(ctx.viewport_id()))
}

/// A tab's tooltip ([`crate::app_bar::tab_tip`] over [`tab_place`]).
#[cfg(test)]
fn tab_tooltip(name: &str, path: Option<&str>, cut: bool, dirty: bool) -> String {
    crate::app_bar::tab_tip(name, &tab_place(path, dirty, None), cut)
}

#[cfg(test)]
use crate::app_bar::{drop_slot, tab_layout as layout, tab_shape};
#[cfg(test)]
use egui::{pos2, vec2};
#[cfg(test)]
use solidcraft_theme::Tokens;

/// Whether the selected tab's design name is being edited in the tab.
#[cfg(test)]
fn renaming_tab(app: &SolveApp) -> bool {
    renaming_tab_state(app.menu.rename.as_ref())
}

#[cfg(test)]
mod tests {
    fn title_commands(app: &mut SolveApp) -> Vec<String> {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| sync_window_title(app, ui.ctx()));
        output.textures_delta.clear();
        output
            .viewport_output
            .into_iter()
            .filter(|(id, _)| *id == egui::ViewportId::ROOT)
            .flat_map(|(_, output)| output.commands)
            .filter_map(|command| match command {
                egui::ViewportCommand::Title(title) => Some(title),
                _ => None,
            })
            .collect()
    }

    /// The diagnostics and a report name the kernel of the design that is shown, not
    /// the program's: a design on the probe beside one on the program's own.
    #[test]
    fn the_reports_name_the_shown_designs_kernel() {
        use solidcraft_engine::doc::kernel_stamp::RunsOn;
        use solidcraft_engine::kernel::held_kernel::WorkKernel;
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.home.open = false;
        let says_probe = |app: &SolveApp| {
            let ticket = crate::issue_report::ticket::system(app, None).1;
            let diagnostics = crate::help::diagnostics(app);
            [ticket.contains("Kernel: all probe ("), diagnostics.contains("Kernel: all probe (")]
        };
        assert_eq!(says_probe(&app), [false; 2]);
        let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        std::sync::Arc::make_mut(&mut app.session.doc).runs_on = RunsOn::only(probe);
        assert_eq!(says_probe(&app), [true; 2]);
        std::sync::Arc::make_mut(&mut app.session.doc).runs_on = RunsOn::default();
        assert_eq!(says_probe(&app), [false; 2]);
    }

    #[test]
    fn unsaved_view_can_move_windows_without_replacing_its_session() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let uid = app.session.uid;
        let revision = app.session.revision;
        let model = app.docs.views.active().id;
        let other = view_duplicate(&mut app, model).unwrap();
        let tab = app.docs.active_tab();
        app.ui.visual_style = 2;
        app.ui.perspective = true;
        let mut child = detach_view(&mut app, other).unwrap();
        assert!(app.session.path.is_none());
        assert_eq!(app.docs.views.active().id, model);
        park_active_look(&mut app);
        exchange_window_views(&mut app, tab, &mut child);
        show_active_look(&mut app);
        assert_eq!(app.docs.views.active().id, other);
        assert_eq!(app.ui.visual_style, 2);
        assert!(app.ui.perspective);
        assert_eq!((app.session.uid, app.session.revision), (uid, revision));
        park_active_look(&mut app);
        exchange_window_views(&mut app, tab, &mut child);
        show_active_look(&mut app);
        assert_eq!(app.ui.visual_style, 0);
        assert!(!app.ui.perspective);
        reattach_window_views(&mut app, tab, child);
        assert!(app.docs.views.get(other).is_some());
        assert_eq!(app.docs.views.active().id, model);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn named_layout_reuses_live_views_and_keeps_extra_views_in_main() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.clear_view_tabs = true;
        let first = app.docs.views.active().id;
        let second = view_duplicate(&mut app, first).unwrap();
        let third = view_duplicate(&mut app, second).unwrap();
        assert!(view_rename(&mut app, third, "Original angle"));
        let window = app.run("tab.view.move_to_window", json!({"view":third})).unwrap()["window"].clone();
        let migrated = crate::prefs::lenient(&json!({"pop_out_window_defaults":{"card_headers":"hover","keep_on_top":true}}));
        assert!(migrated.pop_out_window_defaults.ribbon && migrated.pop_out_window_defaults.ribbon_auto_hide);
        assert_eq!(migrated.pop_out_window_defaults.card_headers, solidcraft_views::CardHeaders::Hover);
        let options = app.run("tab.window.options", json!({"window":window})).unwrap()["options"].clone();
        assert_eq!(
            options,
            json!({"card_headers":"always","interface_size":100,"keep_on_top":false,"panels":false,"ribbon":true,"ribbon_auto_hide":true,"top_bar":"always"})
        );
        let edited = app
            .run(
                "tab.window.set_options",
                json!({"window":window,"card_headers":"hidden","interface_size":150,"keep_on_top":true,"panels":true,"ribbon":false,"ribbon_auto_hide":false,"top_bar":"edge"}),
            )
            .unwrap();
        app.run("window.options.use_as_default", json!({"window":window})).unwrap();
        assert_eq!(serde_json::to_value(app.preferences.pop_out_window_defaults).unwrap(), edited["options"]);
        app.run("tab.view.layout", json!({"window":0,"layout":"side_by_side"})).unwrap();
        assert_eq!(app.run("tab.layout.save", json!({"name":"Side monitors"})).unwrap()["name"], "Side monitors");
        assert_eq!(app.run("tab.layout.list", json!({})).unwrap()["layouts"], json!(["Side monitors"]));
        assert_eq!(crate::view_setups::matching_name(&app).as_deref(), Some("Side monitors"));
        let stored = serde_json::to_value(&app.preferences).unwrap();
        assert!(!stored["view_window_setups"].to_string().contains("Original angle"));
        let prefs = crate::prefs::lenient(&stored);

        let mut target = SolveApp::new(Session::default(), Default::default());
        target.preferences = prefs;
        let uid = target.session.uid;
        let main = target.docs.views.active().id;
        let a = view_duplicate(&mut target, main).unwrap();
        let b = view_duplicate(&mut target, a).unwrap();
        let extra = view_duplicate(&mut target, b).unwrap();
        assert!(view_rename(&mut target, b, "Keep this name"));
        target.run("tab.layout.apply", json!({"name":"Side monitors"})).unwrap();
        assert_eq!(target.session.uid, uid);
        assert_eq!(target.docs.views.views().iter().map(|view| view.id).collect::<Vec<_>>(), [main, a, extra]);
        assert_eq!(target.docs.views.tiles().unwrap().views(), [main, a]);
        let child = target.docs.views.windows().first().unwrap();
        assert_eq!(child.views.ids().collect::<Vec<_>>(), [b]);
        assert_eq!(child.views.active().name, "Keep this name");
        let id = child.id;
        assert_eq!(serde_json::to_value(child.options).unwrap(), edited["options"]);
        target.run("tab.window.set_options", json!({"window":id,"keep_on_top":false})).unwrap();
        assert_eq!(crate::view_setups::matching_name(&target), None);
        target.run("tab.layout.apply", json!({"name":"Side monitors"})).unwrap();
        assert_eq!(target.docs.views.windows().first().unwrap().id, id);
        assert_eq!(target.run("tab.window.options", json!({"window":id})).unwrap()["options"], edited["options"]);
        assert!(target.docs.views.check());
        assert_eq!(target.run("tab.layout.rename", json!({"name":"Side monitors","new_name":"Review"})).unwrap()["new_name"], "Review");
        assert_eq!(target.run("tab.layout.list", json!({})).unwrap()["layouts"], json!(["Review"]));
        assert_eq!(target.run("tab.layout.remove", json!({"name":"Review"})).unwrap()["name"], "Review");
        assert_eq!(target.run("tab.layout.list", json!({})).unwrap()["layouts"], json!([]));
        target.run("tab.window.close", json!({"window":id})).unwrap();
        assert_eq!(target.run("tab.window.options", json!({"window":id})).unwrap_err(), "window_not_found");
        let reopened = target.run("tab.view.move_to_window", json!({"view":b})).unwrap()["window"].clone();
        assert_eq!(target.run("tab.window.options", json!({"window":reopened})).unwrap()["options"], edited["options"]);
    }

    #[test]
    fn malformed_saved_layout_is_hidden_and_cannot_change_the_design() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.view_window_setups.insert(
            "Broken".to_owned(),
            json!({"windows":[{
                "views":1, "level":"full", "placement":null, "tiles":{"view":3}
            }]}),
        );
        let before = app.docs.views.clone();
        assert_eq!(app.run("tab.layout.list", json!({})).unwrap()["layouts"], json!([]));
        assert_eq!(app.run("tab.layout.apply", json!({"name":"Broken"})).unwrap_err(), "no_such_layout");
        assert_eq!(app.docs.views, before);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn pop_out_commands_share_the_design_and_work_in_a_virtual_window() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let uid = app.session.uid;
        let first = app.docs.views.active().id;
        assert_eq!(app.run("tab.view.move_to_window", json!({"view":first})).unwrap_err(), "last_view_of_main_window");
        let second = view_duplicate(&mut app, first).unwrap();
        let moved = app.run("tab.view.move_to_window", json!({"view":second})).unwrap();
        let window = moved["window"].as_u64().unwrap();
        assert_eq!(moved["placement"], Value::Null);
        let listed = app.run("tab.window.list", json!({})).unwrap();
        assert_eq!(listed["windows"][0]["views"], json!([first]));
        assert_eq!(listed["windows"][1]["views"], json!([second]));
        assert_eq!(listed["windows"][1]["display"], Value::Null);
        app.run("tab.view.activate", json!({"id":second,"window":window})).unwrap();
        assert_eq!(app.run("tab.view.activate", json!({"index":0,"window":window})).unwrap()["id"], second);
        assert_eq!(app.run("tab.view.activate", json!({"index":0})).unwrap()["id"], second);
        assert_eq!(app.docs.views.active().id, first);
        assert_eq!(app.run("tab.window.close", json!({"window":window})).unwrap()["returned"], json!([second]));
        assert_eq!(app.session.uid, uid);
        assert!(app.session.path.is_none());
        assert_eq!(app.docs.views.views().iter().map(|view| view.id).collect::<Vec<_>>(), [first, second]);
        assert!(app.docs.views.check());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn detached_view_keeps_its_tab_position_until_an_explicit_reorder() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.clear_view_tabs = true;
        let first = app.docs.views.active().id;
        let middle = view_duplicate(&mut app, first).unwrap();
        let last = view_duplicate(&mut app, middle).unwrap();
        let ids = |app: &SolveApp| crate::view_windows::strip_views(app).into_iter().map(|(_, view)| view.id).collect::<Vec<_>>();

        let moved = app.run("tab.view.move_to_window", json!({"view":middle})).unwrap();
        assert_eq!(ids(&app), [first, middle, last]);
        assert_eq!(moved["window"], 1);
        view_move(&mut app, 0, 1);
        assert_eq!(ids(&app), [last, middle, first]);
        app.run("tab.view.move_to_window", json!({"view":middle,"window":0})).unwrap();
        assert_eq!(ids(&app), [last, middle, first]);
        assert_eq!(app.docs.views.active().id, middle);
    }

    /// A refusal names what is wrong: the main window cannot be renamed and has no options of its own, no
    /// pop-out is open to take options, and a view that does not exist cannot be shown beside.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn window_and_beside_refusals_say_what_is_missing() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let main = app.docs.views.active().id;
        let shown = |app: &mut SolveApp| app.run("tab.view.list", json!({})).unwrap()["views"].clone();
        let before = shown(&mut app);
        let refused = [
            app.run("tab.view.beside", json!({"id":999})).unwrap_err(),
            app.run("tab.view.beside", json!({"id":999,"placement":{"kind":"empty","index":0}})).unwrap_err(),
            app.run("tab.window.rename", json!({"window":0,"name":"Main"})).unwrap_err(),
            app.run("tab.window.options", json!({"window":0})).unwrap_err(),
            app.run("tab.window.set_options", json!({"window":0,"keep_on_top":true})).unwrap_err(),
            app.run("tab.window.options", json!({})).unwrap_err(),
            app.run("tab.window.options", json!({"window":900})).unwrap_err(),
        ];
        assert_eq!(
            refused,
            [
                "no_such_view",
                "no_such_view",
                "cannot_rename_main_window",
                "main_window_has_no_options",
                "main_window_has_no_options",
                "no_pop_out_window",
                "window_not_found"
            ]
        );
        assert_eq!(shown(&mut app), before, "a refusal opens nothing");

        let extra = view_duplicate(&mut app, main).unwrap();
        let window = app.run("tab.view.move_to_window", json!({"view":extra})).unwrap()["window"].clone();
        assert_eq!(app.run("tab.window.rename", json!({"window":window,"name":"Main"})).unwrap()["name"], "Main", "a pop-out takes the name");
        assert_eq!(app.run("tab.window.options", json!({"window":window})).unwrap()["window"], window);
        // A view that is in a pop-out exists: asking to show it beside is not "no such view".
        let beside = app.run("tab.view.beside", json!({"id":extra}));
        assert!(beside.as_ref().err().is_none_or(|e| e != "no_such_view"), "{beside:?}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn layouts_and_commands_target_the_requested_design_window() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let main = app.docs.views.active().id;
        let first = view_duplicate(&mut app, main).unwrap();
        let second = view_duplicate(&mut app, main).unwrap();
        let first_window = app.run("tab.view.move_to_window", json!({"view":first})).unwrap()["window"].clone();
        let second_window = app.run("tab.view.move_to_window", json!({"view":second})).unwrap()["window"].clone();
        assert_ne!(first_window, second_window);

        let opened = app.run("tab.view.open", json!({"window":first_window,"kind":"model"})).unwrap()["id"].clone();
        assert_eq!(app.run("tab.view.layout", json!({"window":first_window,"layout":"stacked"})).unwrap()["shown"], 2);
        assert_eq!(app.run("tab.view.beside", json!({})).unwrap()["shown"], 2);
        assert_eq!(app.run("tab.view.layout", json!({"window":900,"layout":"single"})).unwrap_err(), "no_such_window");

        let listed = app.run("tab.window.list", json!({})).unwrap();
        assert_eq!(listed["windows"][0]["views"], json!([main]));
        assert_eq!(listed["windows"][0]["layout"], "single");
        assert_ne!(listed["windows"][1]["layout"], "single");
        assert_ne!(listed["windows"][2]["layout"], "single");
        assert!(listed["windows"][1]["views"].as_array().unwrap().contains(&opened));

        let moved = app.run("tab.view.move_to_window", json!({"view":second,"window":first_window})).unwrap();
        assert_eq!(moved["from"], second_window);
        assert_eq!(moved["window"], first_window);
        assert_eq!(moved["closed_source"], false);
        let moved = app.run("tab.view.move_to_window", json!({"view":second,"window":0})).unwrap();
        assert_eq!(moved["window"], 0);
        assert_eq!(app.docs.views.active().id, second);
        assert!(app.docs.views.check());
    }

    #[test]
    fn layout_menu_commands_link_visible_cameras_without_changing_their_projection() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("tab.view.layout", json!({"layout":"side_by_side","window":0})).unwrap();
        let active = app.docs.views.active().id;
        let other = visible_view_ids(&app).into_iter().find(|id| *id != active).unwrap();
        let mut perspective = app.docs.views.get(other).unwrap().spec.unwrap().camera;
        perspective.fov = 0.5;
        app.docs.views.set_spec(other, solidcraft_viewport::ViewSpec::new(perspective));
        let initial_angle = perspective.yaw;
        let hidden = view_duplicate(&mut app, active).unwrap();
        assert!(focus_view(&mut app, active));
        let hidden_spec = app.docs.views.get(hidden).unwrap().spec;

        app.cam.set_view(solidcraft_viewport::StandardView::Left);
        app.run("tab.view.link", json!({"window":0,"mode":"orientation"})).unwrap();
        let changed = app.docs.views.get(other).unwrap().spec.unwrap().camera;
        assert_ne!(changed.yaw, initial_angle);
        assert_eq!((changed.yaw, changed.pitch), (app.cam.yaw, app.cam.pitch));
        assert_eq!(changed.distance, perspective.distance);
        assert_eq!(changed.fov, perspective.fov);
        assert_eq!(app.docs.views.get(hidden).unwrap().spec, hidden_spec);

        app.run("tab.view.link", json!({"window":0,"mode":"zoom"})).unwrap();
        app.cam.set_view(solidcraft_viewport::StandardView::Top);
        app.cam.zoom_at(0.5, None);
        sync_linked_active(&mut app);
        let zoomed = app.docs.views.get(other).unwrap().spec.unwrap().camera;
        assert_eq!(zoomed.yaw, changed.yaw);
        assert_eq!(zoomed.fov, perspective.fov);
        // Both views are drawn parallel: the other's stored angle is not what it shows, so the
        // same distance shows the same height.
        assert_eq!(zoomed.distance, app.cam.distance);
        assert_eq!(app.run("tab.view.equal_sizes", json!({"window":0})).unwrap()["shown"], 2);
        assert_eq!(app.run("tab.view.reset_cameras", json!({"window":0})).unwrap()["shown"], 2);
    }

    /// Linked zoom gives the views the size each one shows: a perspective view beside a parallel
    /// one draws the model at the same height. A view framed past the zoom's 1e7 distance bound
    /// (a model kilometres across) passes its height on as it is, not pulled to the bound.
    #[test]
    fn linked_zoom_matches_the_drawn_height_in_each_views_projection() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.run("tab.view.layout", json!({"layout":"side_by_side","window":0})).unwrap();
        let active = app.docs.views.active().id;
        let other = visible_view_ids(&app).into_iter().find(|id| *id != active).unwrap();
        app.ui.perspective = true;
        with_view_look(&mut app, other, |app| app.ui.perspective = false);
        app.run("tab.view.link", json!({"window":0,"mode":"zoom"})).unwrap();
        let drawn = |app: &mut SolveApp, id: u64| with_view_look(app, id, |app| crate::viewport::drawn_camera(app).half_height());
        for distance in [80.0, 2e7] {
            app.cam.distance = distance;
            sync_linked_active(&mut app);
            let (shown, linked) = (drawn(&mut app, active), drawn(&mut app, other));
            assert!(shown < distance * 0.4, "distance {distance}: the shown view is drawn in perspective ({shown})");
            assert!((linked - shown).abs() < 1e-9 * shown, "distance {distance}: the linked view shows {linked} beside {shown}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn clean_window_only_changes_the_requested_window() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let main = app.docs.views.active().id;
        let other = view_duplicate(&mut app, main).unwrap();
        let child = app.run("tab.view.move_to_window", json!({"view":other})).unwrap()["window"].clone();
        assert_eq!(app.run("tab.window.clean", json!({"window":child,"on":true})).unwrap()["on"], true);
        let levels = app.run("tab.window.list", json!({})).unwrap();
        assert_eq!(levels["windows"][0]["level"], "full");
        assert_eq!(levels["windows"][1]["level"], "clean");
        assert_eq!(app.run("tab.window.clean", json!({"window":child})).unwrap()["on"], false);
        assert_eq!(app.run("tab.window.list", json!({})).unwrap()["windows"][1]["level"], "views_only");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn drag_placement_uses_the_release_display_and_menu_placement_cascades() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        crate::view_windows::prepare(&mut app, &ctx);
        crate::view_windows::refresh_displays(&mut app, || {
            vec![
                crate::panel_runtime::NativeMonitor {
                    name: Some("primary".into()),
                    bounds: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1920.0, 1080.0)),
                    scale: 1.0,
                    primary: true,
                },
                crate::panel_runtime::NativeMonitor {
                    name: Some("second".into()),
                    bounds: egui::Rect::from_min_max(egui::pos2(-1200.0, 0.0), egui::pos2(0.0, 1000.0)),
                    scale: 1.25,
                    primary: false,
                },
            ]
        });
        let main = app.docs.views.active().id;
        let first = view_duplicate(&mut app, main).unwrap();
        crate::view_windows::drag_drop(&mut app, first, None, Some(egui::pos2(-600.0, 650.0))).unwrap();
        let second = view_duplicate(&mut app, main).unwrap();
        app.run("tab.view.move_to_window", json!({"view":second})).unwrap();
        let windows = app.run("tab.window.list", json!({})).unwrap();
        assert_eq!(windows["windows"][1]["display"], "second");
        assert_eq!(windows["windows"][1]["placement"], json!({"x":80.0,"y":240.0,"w":800.0,"h":560.0,"maximised":false,"fullscreen":false}));
        assert_eq!(windows["windows"][2]["display"], "primary");
        assert_eq!(windows["windows"][2]["placement"]["x"], 592.0);
        assert_eq!(windows["windows"][2]["placement"]["y"], 292.0);
    }

    #[test]
    fn preparing_view_windows_reads_native_scale_in_a_frame() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let context = egui::Context::default();
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.5);
        let mut prepared = false;
        context
            .run_ui(input, |ui| {
                crate::view_windows::prepare(&mut app, ui.ctx());
                prepared = true;
            })
            .drop_without_applying_deltas();
        assert!(prepared);
    }

    #[test]
    fn only_a_listed_fingerprint_is_trusted() {
        assert!(trusted_fingerprint("0123456789ABCDEF, fedcba9876543210", "0123456789abcdef"));
        assert!(trusted_fingerprint("0123456789ABCDEF; fedcba9876543210", "FEDCBA9876543210"));
        // `gpg --fingerprint` prints a fingerprint in groups of four.
        assert!(trusted_fingerprint("0123 4567 89AB CDEF", "0123456789ABCDEF"));
        assert!(!trusted_fingerprint("", "0123456789ABCDEF"));
        assert!(!trusted_fingerprint("1111111111111111", "0123456789ABCDEF"));
        assert!(!trusted_fingerprint("0123456789ABCDEF", ""));
        // Two fingerprints must be separated by a comma; a run of spaces is one grouped fingerprint.
        assert!(!trusted_fingerprint("0123456789ABCDEF 1111111111111111", "0123456789ABCDEF"));
    }

    #[test]
    fn an_untrusted_user_id_is_not_shown_for_a_valid_signature() {
        let record = solidcraft_engine::io::ProvenanceRecord {
            signer: solidcraft_engine::io::ProvenanceSigner::OpenPgp {
                fingerprint: "0123456789ABCDEF".into(),
                user_id: Some("Alice <alice@example.invalid>".into()),
            },
            author: Some("Alice".into()),
            tool: None,
            note: None,
            created: None,
            app: "test".into(),
            format: "solidcraft/55".into(),
            pending: Vec::new(),
            document: [0; 32],
            container: [0; 32],
            parts: 0,
            signature_valid: true,
            covered: true,
        };
        let report = solidcraft_engine::io::ProvenanceReport {
            chain: Default::default(),
            records: vec![record],
            status: solidcraft_engine::io::ProvenanceStatus::Valid,
        };
        let record = report.newest().unwrap();
        assert_eq!(record.signer.fingerprint(), "0123456789ABCDEF");
        assert_eq!(signer_name(record), "Alice <alice@example.invalid>");
        assert!(!trusted_fingerprint("", &record.signer.fingerprint()));
        assert!(trusted_fingerprint("0123 4567 89AB CDEF", &record.signer.fingerprint()));
    }

    #[test]
    fn tab_badges_show_the_last_check_or_that_the_file_is_signed() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let record = solidcraft_engine::io::ProvenanceRecord {
            signer: solidcraft_engine::io::ProvenanceSigner::OpenPgp { fingerprint: "0123456789ABCDEF".into(), user_id: None },
            author: None,
            tool: None,
            note: None,
            created: None,
            app: "test".into(),
            format: "solidcraft/55".into(),
            pending: Vec::new(),
            document: [0; 32],
            container: [0; 32],
            parts: 0,
            signature_valid: true,
            covered: true,
        };
        h.app.session.provenance = Some(solidcraft_engine::io::ProvenanceReport {
            chain: Default::default(),
            records: vec![record],
            status: solidcraft_engine::io::ProvenanceStatus::Valid,
        });
        h.app.session.mark_saved();
        h.app.preferences.trusted_signing_keys = "0123456789ABCDEF".into();
        assert_eq!(tab_badges(&h.app), vec![Some(crate::app_bar::TabBadge::Verified)]);
        h.app.session.provenance = Some(solidcraft_engine::io::ProvenanceReport {
            chain: Default::default(),
            records: vec![],
            status: solidcraft_engine::io::ProvenanceStatus::Valid,
        });
        h.app.preferences.trusted_signing_keys.clear();
        assert_eq!(tab_badges(&h.app), vec![Some(crate::app_bar::TabBadge::Signed)]);
        h.app.session.provenance = None;
        h.app.session.provenance_chain = Some(solidcraft_engine::io::ProvenanceChain { records: vec![vec![1]], truncated: false });
        assert_eq!(tab_badges(&h.app), vec![Some(crate::app_bar::TabBadge::Signed)]);
    }

    #[test]
    fn window_title_tracks_live_design_save_rename_switch_and_open() {
        let mut a = app();
        a.home.open = false;
        let initial = a.session.doc.name.clone();
        assert_eq!(title_commands(&mut a), [format!("{initial} — SolidCraft")]);
        assert!(title_commands(&mut a).is_empty(), "unchanged frames send no command");
        a.session.execute("component.rename", &json!({"component": 0, "name": "Bracket"})).unwrap();
        assert_eq!(title_commands(&mut a), ["Bracket * — SolidCraft"]);
        let path = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-window-title-{}.solidcraft", std::process::id()));
        let path = path.to_string_lossy().into_owned();
        a.session.execute("file.save", &json!({"path": path})).unwrap();
        let saved = a.session.doc.name.clone();
        assert_eq!(title_commands(&mut a), [format!("{saved} — SolidCraft")]);
        a.session.execute("component.rename", &json!({"component": 0, "name": "Housing"})).unwrap();
        assert_eq!(title_commands(&mut a), ["Housing * — SolidCraft"]);
        a.session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(title_commands(&mut a), [format!("{saved} — SolidCraft")]);
        new_tab(&mut a);
        let blank = a.session.doc.name.clone();
        assert_eq!(title_commands(&mut a), [format!("{blank} — SolidCraft")]);
        switch(&mut a, 0);
        assert_eq!(title_commands(&mut a), [format!("{saved} — SolidCraft")]);
        switch(&mut a, 1);
        title_commands(&mut a);
        a.open_path(&path);
        assert_eq!(title_commands(&mut a), [format!("{saved} — SolidCraft")]);
        a.session.execute("component.rename", &json!({"component": 0, "name": "Saved copy"})).unwrap();
        assert_eq!(title_commands(&mut a), ["Saved copy * — SolidCraft"]);
        let copy = format!("{path}.copy.solidcraft");
        a.session.execute("file.save_as", &json!({"path": copy})).unwrap();
        let copy_name = std::path::Path::new(&copy).file_stem().unwrap().to_str().unwrap();
        assert_eq!(title_commands(&mut a), [format!("{copy_name} — SolidCraft")]);
        a.open_path(&path);
        assert_eq!(title_commands(&mut a), [format!("{saved} — SolidCraft")]);
        std::fs::remove_file(copy).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn window_title_respects_home_and_embedded_hosts() {
        let mut a = app();
        a.home.open = true;
        assert_eq!(title_commands(&mut a), ["SolidCraft"]);
        assert!(title_commands(&mut a).is_empty());
        a.home.open = false;
        let name = a.session.doc.name.clone();
        assert_eq!(title_commands(&mut a), [format!("{name} — SolidCraft")]);
        for editor in [false, true] {
            let mut embedded = app();
            embedded.home.open = false;
            embedded.embedded = !editor;
            embedded.embed_editor = editor;
            assert!(title_commands(&mut embedded).is_empty(), "the host owns the title");
        }
    }

    #[test]
    fn window_title_keeps_existing_design_when_start_page_is_shown() {
        let mut a = app();
        a.home.open = false;
        a.session.execute("component.rename", &json!({"component": 0, "name": "Bracket"})).unwrap();
        assert_eq!(title_commands(&mut a), ["Bracket * — SolidCraft"]);
        a.home.open = true;
        assert!(title_commands(&mut a).is_empty(), "opening the start page does not close the design");
        close(&mut a, 0, true);
        assert_eq!(title_commands(&mut a), ["SolidCraft"], "closing the last design leaves only the blank placeholder");
    }

    #[test]
    fn window_title_formats_dirty_state_and_suppresses_unchanged_titles() {
        crate::i18n::install();
        let mut title = WindowTitle::default();
        assert_eq!(title.update(Some("Plate"), false, "en", None).as_deref(), Some("Plate — SolidCraft"));
        assert!(title.update(Some("Plate"), false, "en", None).is_none());
        assert_eq!(title.update(Some("Plate"), true, "en", None).as_deref(), Some("Plate * — SolidCraft"));
        assert_eq!(title.update(None, true, "en", None).as_deref(), Some("SolidCraft"));
        assert!(title.update(None, false, "fr", None).is_none());
        // A design named like a feature keeps its name; one never named is translated (#42127).
        assert_eq!(title.update(Some("Wedge2"), false, "de", None).as_deref(), Some("Wedge2 — SolidCraft"));
        assert_eq!(title.update(Some("Untitled"), false, "de", None).as_deref(), Some("Ohne Titel — SolidCraft"));
        // The kernel the designs are built on, when it is not solidcore, and back.
        assert_eq!(title.update(Some("Plate"), false, "en", Some("other")).as_deref(), Some("Plate — SolidCraft (other)"));
        assert!(title.update(Some("Plate"), false, "en", Some("other")).is_none());
        assert_eq!(title.update(Some("Plate"), false, "en", None).as_deref(), Some("Plate — SolidCraft"));
        assert_eq!(title.update(None, false, "en", Some("other")).as_deref(), Some("SolidCraft (other)"));
    }

    #[test]
    fn reopening_saved_design_preserves_dirty_session_and_view() {
        let mut a = super::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let path = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-reopen-{}.solidcraft", std::process::id()));
        let path = path.to_string_lossy().into_owned();
        a.session.execute("file.save", &serde_json::json!({"path": path})).unwrap();
        a.session.execute("solid.box", &serde_json::json!({"length": 10, "width": 12, "height": 14})).unwrap();
        a.session.selection = vec![solidcraft_engine::Sel::Body { name: "Body1".into() }];
        a.cam.distance = 123.0;
        a.session.visibility.hidden_profiles = vec![7];
        let doc = a.session.doc.clone();
        let undo = a.session.undo.len();
        let cam = a.cam;
        a.open_path(&path);
        assert_eq!(a.docs.count(), 1);
        assert!(std::sync::Arc::ptr_eq(&doc, &a.session.doc));
        assert!(a.session.is_dirty());
        assert_eq!(a.session.undo.len(), undo);
        assert_eq!(a.cam, cam);
        assert_eq!(a.session.selection.len(), 1);
        assert_eq!(a.session.visibility.hidden_profiles, vec![7]);
        super::new_tab(&mut a);
        a.open_path(&path);
        assert_eq!(a.docs.count(), 2);
        assert_eq!(a.docs.active, 0);
        assert!(std::sync::Arc::ptr_eq(&doc, &a.session.doc));
        assert_eq!(a.cam, cam);
        assert_eq!(a.session.selection.len(), 1);
        assert_eq!(a.session.visibility.hidden_profiles, vec![7]);
        assert_eq!(a.session.undo.len(), undo);
        assert!(a.session.is_dirty());
        std::fs::remove_file(&path).unwrap();
        a.open_path(&path);
        assert_eq!(a.docs.count(), 2);
        assert!(std::sync::Arc::ptr_eq(&doc, &a.session.doc));
    }

    #[test]
    fn follow_file_rename_updates_every_open_tab_title() {
        let mut a = app();
        a.session.doc_mut().name = "Plate".into();
        a.session.path = Some("opfs://Plate.solidcraft".into());
        a.session.user_named = false;
        new_tab(&mut a);
        a.session.doc_mut().name = "Other".into();
        a.session.path = Some("opfs://Other.solidcraft".into());
        // Background tab is Plate; active is Other.
        follow_file_rename(&mut a, "opfs://Plate.solidcraft", "opfs://Bracket.solidcraft");
        assert_eq!(a.session.doc.name, "Other");
        assert_eq!(a.session.path.as_deref(), Some("opfs://Other.solidcraft"));
        let bg = a.docs.background().next().expect("background Plate");
        assert_eq!(bg.doc.name, "Bracket");
        assert_eq!(bg.path.as_deref(), Some("opfs://Bracket.solidcraft"));
        switch(&mut a, 0);
        assert_eq!(a.session.doc.name, "Bracket");
    }

    #[test]
    fn reuse_tracks_save_as_missing_files_and_full_capacity() {
        let mut a = app();
        a.session.path = Some("original.solidcraft".into());
        let original = a.session.doc.clone();
        // Save As updates the live path; lookup must not retain the old identity.
        a.session.path = Some("renamed.solidcraft".into());
        assert!(!reuse_path(&mut a, "original.solidcraft").unwrap());
        for _ in 1..MAX_OPEN {
            new_tab(&mut a);
        }
        assert_eq!(a.docs.count(), MAX_OPEN);
        assert!(reuse_path(&mut a, "renamed.solidcraft").unwrap());
        assert_eq!(a.docs.active, 0);
        assert!(std::sync::Arc::ptr_eq(&original, &a.session.doc));
        assert!(!reuse_path(&mut a, "elsewhere/renamed.solidcraft").unwrap());
        assert_eq!(a.docs.count(), MAX_OPEN);
        a.home.open = true;
        assert!(reuse_path(&mut a, "renamed.solidcraft").unwrap());
        assert!(!a.home.open);
    }

    #[test]
    fn saved_tabs_show_file_names_and_unsaved_tabs_keep_design_names() {
        let mut a = app();
        let design = a.session.doc.name.clone();
        assert_eq!(tabs_info(&a)[0].0, design);
        a.session.path = Some("parts/bracket.solidcraft".into());
        assert_eq!(tabs_info(&a)[0].0, "bracket");
        // Save As under a new revision name: the tab follows the file, not the design's first name.
        a.session.path = Some("parts/bracket rev B.solidcraft".into());
        assert_eq!(tabs_info(&a)[0].0, "bracket rev B");
        new_tab(&mut a);
        let names: Vec<String> = tabs_info(&a).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names.first().map(String::as_str), Some("bracket rev B"));
        assert_eq!(names.len(), 2);
    }

    #[test]
    fn reuse_does_not_claim_a_switch_while_a_picker_is_open() {
        let mut a = app();
        a.session.path = Some("picker.solidcraft".into());
        new_tab(&mut a);
        a.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
        a.pick_open(|_, _| {});
        assert!(a.file_picker_busy());
        assert!(reuse_path(&mut a, "picker.solidcraft").is_err());
        assert_eq!(a.docs.active, 1);
        assert_eq!(a.docs.count(), 2);
    }

    use super::*;
    use crate::Services;
    use egui::Color32;

    /// A harness with the design open (not the start page).
    fn design_open() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        h
    }

    /// A double-click on design tab `i`, as a person gives it.
    fn double_click_tab(h: &mut crate::scenario::Harness, i: usize) {
        h.step(&json!({"click": {"handle": format!("tab:design:{i}")}, "double": true})).unwrap();
        h.frames(2);
    }

    #[test]
    fn double_clicking_the_design_tab_renames_the_design_with_enter() {
        let mut h = design_open();
        let before = h.app.session.doc.name.clone();
        double_click_tab(&mut h, 0);
        assert!(renaming_tab(&h.app), "the tab's name is being edited");
        assert!(crate::scenario::rect_of("tab:rename").is_some(), "the field is in the tab");
        // The whole name is selected, so typing replaces it.
        h.step(&json!({"text": "Bracket"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.name, "Bracket");
        assert_eq!(tabs_info(&h.app).first().map(|(name, _)| name.as_str()), Some("Bracket"), "the tab shows it");
        assert!(!renaming_tab(&h.app) && crate::scenario::rect_of("tab:rename").is_none(), "the field closed");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.name, before, "a rename is undone like any change");
    }

    #[test]
    fn clicking_elsewhere_keeps_the_new_name() {
        let mut h = design_open();
        double_click_tab(&mut h, 0);
        let narrow = crate::scenario::rect_of("tab:rename").unwrap().width();
        h.step(&json!({"text": "Hinge bracket, left"})).unwrap();
        h.frames(1);
        let wide = crate::scenario::rect_of("tab:rename").unwrap().width();
        assert!(wide > narrow, "the tab grows with the name typed: {narrow} then {wide}");
        h.step(&json!({"click": [800.0, 600.0]})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.name, "Hinge bracket, left");
        assert!(!renaming_tab(&h.app));
    }

    #[test]
    fn escape_a_blank_name_or_the_same_name_change_nothing() {
        for finish in ["escape", "blank", "same"] {
            let mut h = design_open();
            let (before, undo) = (h.app.session.doc.name.clone(), h.app.session.undo.len());
            double_click_tab(&mut h, 0);
            match finish {
                "escape" => {
                    h.step(&json!({"text": "Discarded"})).unwrap();
                    h.step(&json!({"key": "Escape"})).unwrap();
                }
                "blank" => {
                    h.step(&json!({"text": "   "})).unwrap();
                    h.step(&json!({"key": "Enter"})).unwrap();
                }
                _ => h.step(&json!({"key": "Enter"})).unwrap(),
            }
            h.frames(2);
            assert_eq!((h.app.session.doc.name.clone(), h.app.session.undo.len()), (before, undo), "{finish}: unchanged");
            assert!(!h.app.session.is_dirty(), "{finish}: nothing to save");
            assert!(!renaming_tab(&h.app), "{finish}: the field closed");
        }
    }

    #[test]
    fn a_name_longer_than_a_design_takes_is_cut_to_fit() {
        let mut h = design_open();
        double_click_tab(&mut h, 0);
        h.step(&json!({"text": "x".repeat(MAX_DESIGN_NAME + 40)})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.name, "x".repeat(MAX_DESIGN_NAME), "the command takes it, cut to 128 characters");
    }

    /// The field and the command both count characters: a hundred `ł` (200 bytes) is taken.
    #[test]
    fn a_long_name_with_accented_letters_is_taken() {
        let mut h = design_open();
        double_click_tab(&mut h, 0);
        h.step(&json!({"text": "ł".repeat(100)})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.name, "ł".repeat(100));
        assert!(!renaming_tab(&h.app), "the field closed");
    }

    /// A refused name keeps the tab's field open with the name selected: the design takes a
    /// number when a component already has the typed name, and a 128-character name with a
    /// number is too long.
    #[test]
    fn a_refused_tab_name_keeps_the_field_open() {
        let mut h = design_open();
        let taken = "x".repeat(128);
        h.app.run("component.create", json!({"name": taken, "activate": false})).unwrap();
        let before = h.app.session.doc.name.clone();
        double_click_tab(&mut h, 0);
        h.step(&json!({"text": taken})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(renaming_tab(&h.app), "the field stays open after a refused name");
        assert_eq!(h.app.session.doc.name, before);
        let (text, _, error) = h.app.status.clone().expect("the refusal is shown");
        assert!(error && text.contains("1…128 characters"), "{text}");
        h.step(&json!({"text": "Short"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.name, "Short", "the next keystrokes replace the name");
        assert!(!renaming_tab(&h.app));
    }

    /// A refused tab name is given up when another design is shown: it never lands on that
    /// design's tab, and Enter there renames nothing.
    #[test]
    fn a_refused_tab_name_is_given_up_when_another_tab_is_shown() {
        let mut h = design_open();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.frames(2);
        let taken = "x".repeat(128);
        h.app.run("component.create", json!({"name": taken, "activate": false})).unwrap();
        let names = |h: &crate::scenario::Harness| tabs_info(&h.app).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        let before = names(&h);
        double_click_tab(&mut h, 1);
        h.step(&json!({"text": taken})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(renaming_tab(&h.app), "refused, so the field stays");
        h.step(&json!({"click": {"handle": "tab:design:0"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.active, 0);
        assert!(!renaming_tab(&h.app), "the refused name is given up with its design");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(names(&h), before, "no design was renamed");
    }

    /// A refused tab name is given up when the last design is closed: it never lands on the new
    /// design that takes its place.
    #[test]
    fn a_refused_tab_name_is_given_up_when_the_last_design_closes() {
        let mut h = design_open();
        let taken = "x".repeat(128);
        h.app.run("component.create", json!({"name": taken, "activate": false})).unwrap();
        double_click_tab(&mut h, 0);
        h.step(&json!({"text": taken})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(renaming_tab(&h.app), "refused, so the field stays");
        close(&mut h.app, 0, true);
        h.frames(2);
        assert!(!renaming_tab(&h.app), "the refused name is given up with its design");
        let fresh = h.app.session.doc.name.clone();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.name, fresh, "the new design is not renamed");
    }

    /// Clicking away from a refused tab name commits it again, is refused again, and keeps the
    /// field, as the other rename editors do.
    #[test]
    fn clicking_away_from_a_refused_tab_name_keeps_the_field() {
        let mut h = design_open();
        let taken = "x".repeat(128);
        h.app.run("component.create", json!({"name": taken, "activate": false})).unwrap();
        let before = h.app.session.doc.name.clone();
        double_click_tab(&mut h, 0);
        h.step(&json!({"text": taken})).unwrap();
        h.step(&json!({"click": [700, 500]})).unwrap();
        h.frames(2);
        assert!(renaming_tab(&h.app), "the field stays after a refused click-away");
        assert_eq!(h.app.session.doc.name, before);
    }

    /// A view's refused name (control characters pasted in) keeps its sub-tab's field open with
    /// the name selected, as the design tab does; the next keystrokes replace it.
    #[test]
    fn a_refused_view_name_keeps_the_field_open() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.design_views_as_tabs = true;
        h.app.home.open = false;
        let call =
            |h: &mut crate::scenario::Harness, command: &str, params: Value| h.call("engine.execute", json!({"command": command, "params": params}));
        let id = call(&mut h, "tab.view.open", json!({"kind": "animation"}))["result"]["id"].as_u64().unwrap();
        assert_eq!(call(&mut h, "tab.view.rename", json!({}))["ok"], true);
        h.frames(2);
        if let Some(r) = h.app.docs.view_rename.as_mut() {
            r.text = "Bad\u{7}name".into();
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.docs.view_rename.is_some(), "the field stays open after a refused name");
        let (text, _, error) = h.app.status.clone().expect("the refusal is shown");
        assert!(error && text.contains("control characters"), "{text}");
        assert_eq!(h.app.docs.views.get(id).map(|v| v.name.as_str()), Some("Animation 1"));
        h.step(&json!({"text": "Good"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.views.get(id).map(|v| v.name.as_str()), Some("Good"), "the next keystrokes replace the name");
        assert!(h.app.docs.view_rename.is_none());
    }

    #[test]
    fn with_the_preference_off_a_double_click_does_not_rename() {
        let mut h = design_open();
        h.call("ui.prefs", json!({"tab_double_click_renames": false}));
        h.frames(2);
        double_click_tab(&mut h, 0);
        assert!(!renaming_tab(&h.app) && crate::scenario::rect_of("tab:rename").is_none());
    }

    /// A double-click on a view's sub-tab shows the view and opens its name in the sub-tab, as on
    /// the design's own tab: typing replaces it and Enter keeps it. With the preference off, the
    /// two clicks only show the view.
    #[test]
    fn double_clicking_a_view_sub_tab_renames_the_view() {
        for renames in [true, false] {
            let mut h = design_open();
            h.app.preferences.design_views_as_tabs = true;
            h.call("ui.prefs", json!({"tab_double_click_renames": renames}));
            let call = |h: &mut crate::scenario::Harness, command: &str, params: Value| {
                h.call("engine.execute", json!({"command": command, "params": params}))
            };
            let view = call(&mut h, "tab.view.open", json!({"kind": "animation"}))["result"]["id"].as_u64().unwrap();
            assert_eq!(call(&mut h, "tab.view.activate", json!({"index": 0}))["ok"], true, "the Model view is shown");
            h.frames(2);
            h.step(&json!({"click": {"handle": "tab:view:1"}, "double": true})).unwrap();
            h.frames(2);
            assert_eq!(h.app.docs.views.active().id, view, "renames: {renames}: the view is shown");
            assert_eq!(h.app.docs.view_rename.as_ref().map(|r| r.view), renames.then_some(view), "renames: {renames}");
            assert_eq!(crate::scenario::rect_of("tab:rename").is_some(), renames, "renames: {renames}: the field is in the sub-tab");
            if renames {
                h.step(&json!({"text": "Opening motion"})).unwrap();
                h.step(&json!({"key": "Enter"})).unwrap();
                h.frames(2);
            }
            let name = h.app.docs.views.get(view).map(|view| view.name.clone());
            assert_eq!(name.as_deref(), Some(if renames { "Opening motion" } else { "Animation 1" }), "renames: {renames}");
            assert!(h.app.docs.view_rename.is_none(), "renames: {renames}: the field closed");
        }
    }

    /// #5868: a tab's tooltip says where its design is saved (home as `~`), or that it isn't
    /// yet, with the full name above when the tab cut the name short. #11408: a saved design with
    /// changes not saved yet says so below, since a cut name hides the tab's bullet.
    #[test]
    fn tab_tooltip_says_where_the_design_is_saved() {
        crate::i18n::install();
        assert_eq!(tab_tooltip("plate", Some("/srv/designs/plate.solidcraft"), false, false), "/srv/designs/plate.solidcraft");
        assert_eq!(tab_tooltip("a-long-name", Some("/srv/a-long-name.solidcraft"), true, false), "a-long-name\n/srv/a-long-name.solidcraft");
        assert_eq!(tab_tooltip("Untitled", None, false, false), "Not saved yet");
        assert_eq!(tab_tooltip("Untitled", None, true, false), "Untitled\nNot saved yet");
        assert_eq!(tab_tooltip("plate", Some("/srv/designs/plate.solidcraft"), false, true), "/srv/designs/plate.solidcraft\nUnsaved changes");
        assert_eq!(
            tab_tooltip("a-long-name", Some("/srv/a-long-name.solidcraft"), true, true),
            "a-long-name\n/srv/a-long-name.solidcraft\nUnsaved changes"
        );
        // A design never saved says so already, changed or not.
        assert_eq!(tab_tooltip("Untitled", None, true, true), "Untitled\nNot saved yet");
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).filter(|h| !h.is_empty()) {
            // The abbreviation keeps the relative path's native separators after `~/`.
            let relative = std::path::Path::new("Designs").join("bracket.solidcraft");
            let path = std::path::Path::new(&home).join(&relative);
            assert_eq!(tab_tooltip("bracket", path.to_str(), false, false), format!("~/{}", relative.display()));
        }
    }

    #[test]
    fn closed_picture_uploads_are_fresh_on_reopen_while_live_and_background_uploads_survive() {
        use std::sync::Arc;
        let mut app = app();
        app.home.open = false;
        let closed = app.docs.views.open(ViewKind::Model, None, false);
        let live = app.docs.views.open(ViewKind::Model, None, false);
        let mut closed_look = ViewLook::from_ui(&app.ui);
        closed_look.options.show_grid = false;
        closed_look.motion.spin = true;
        let old = closed_look.scenes.mark_uploaded_for_test(71);
        app.docs.navigation.insert(closed, closed_look);
        let mut live_look = ViewLook::from_ui(&app.ui);
        let kept = live_look.scenes.mark_uploaded_for_test(72);
        app.docs.navigation.insert(live, live_look);
        assert!(app.docs.views.close(closed));
        let mut background = DocSlot::new(solidcraft_engine_app::session());
        let background_id = (1u64 << 40) + 7;
        background.views =
            ViewSet::from_json(&json!({"views":[{"id":background_id,"kind":"model","name":"Background"}],"active":background_id})).unwrap();
        let mut background_look = ViewLook::from_ui(&app.ui);
        let hidden = background_look.scenes.mark_uploaded_for_test(73);
        background.navigation.insert(background_id, background_look);
        app.docs.slots = vec![None, Some(background)];
        app.docs.active = 0;
        let root_slots = app.viewport.upload_slots_for_test();
        let slots = live_view_picture_slots(&mut app);
        assert!(slots.contains(&0) && slots.contains(&live) && slots.contains(&background_id));
        assert!(!slots.contains(&closed));
        let cleared = &app.docs.navigation[&closed];
        let fresh = cleared.scenes.upload_slots_for_test();
        assert!(!cleared.options.show_grid && cleared.motion.spin, "closing keeps preferences and navigation state");
        for (old, fresh) in old.iter().zip(&fresh) {
            assert!(!Arc::ptr_eq(old, fresh), "Reopen must republish after the renderer released its consumed scene");
        }
        for (before, after) in kept.iter().zip(app.docs.navigation[&live].scenes.upload_slots_for_test()) {
            assert!(Arc::ptr_eq(before, &after), "a live view's consumed upload is still valid");
        }
        let background = app.docs.slots[1].as_ref().unwrap();
        for (before, after) in hidden.iter().zip(background.navigation[&background_id].scenes.upload_slots_for_test()) {
            assert!(Arc::ptr_eq(before, &after), "a background design's picture stays live");
        }
        for (before, after) in root_slots.iter().zip(app.viewport.upload_slots_for_test()) {
            assert!(Arc::ptr_eq(before, &after), "root's active CPU state is untouched");
        }
        let _ = live_view_picture_slots(&mut app);
        for (before, after) in fresh.iter().zip(app.docs.navigation[&closed].scenes.upload_slots_for_test()) {
            assert!(Arc::ptr_eq(before, &after), "a closed cache is retired once rather than reallocated each frame");
        }
        assert_eq!(view_reopen(&mut app), Some(closed));
        for (expected, actual) in fresh.iter().zip(app.viewport.upload_slots_for_test()) {
            assert!(Arc::ptr_eq(expected, &actual));
        }
        assert_eq!(app.viewport.upload_keys_for_test(), [0; 4], "reopening regenerates every consumed upload");
    }

    /// A replaced graphics device holds nothing the views uploaded: the view on screen and the
    /// tiles beside it all build and upload their scenes again.
    #[test]
    fn a_replaced_device_uploads_every_shown_view_again() {
        let mut app = app();
        let root = app.docs.views.active().id;
        let tile = view_duplicate(&mut app, root).unwrap();
        let mut shown = ViewLook::from_ui(&app.ui);
        let _ = shown.scenes.mark_uploaded_for_test(41);
        shown.scenes.swap(&mut app.viewport);
        let mut beside = ViewLook::from_ui(&app.ui);
        let _ = beside.scenes.mark_uploaded_for_test(42);
        app.docs.navigation.insert(tile, beside);
        assert_eq!(app.viewport.upload_keys_for_test()[..3], [41; 3]);
        app.device_replaced();
        assert_eq!(app.viewport.upload_keys_for_test()[..3], [0; 3], "the view on screen uploads again");
        assert_eq!(app.docs.navigation[&tile].scenes.upload_keys_for_test(), [0; 4], "the tile uploads again");
        assert!(app.viewport.gpu_preparing, "the view says it is being prepared until the new pipelines are in");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn native_window_ownership_retains_live_uploads_in_background_designs() {
        use std::sync::Arc;
        let mut app = app();
        let tab = app.docs.active_tab();
        let root = app.docs.views.active().id;
        let native = view_duplicate(&mut app, root).unwrap();
        let window = app.run("tab.view.move_to_window", json!({"view":native})).unwrap()["window"].as_u64().unwrap() as u32;
        let mut look = ViewLook::from_ui(&app.ui);
        let uploads = look.scenes.mark_uploaded_for_test(83);
        app.docs.navigation.insert(native, look);
        let live = live_view_picture_slots(&mut app);
        assert!(!live.contains(&native), "native views use isolated GPU slots");
        for (before, after) in uploads.iter().zip(app.docs.navigation[&native].scenes.upload_slots_for_test()) {
            assert!(Arc::ptr_eq(before, &after), "native views are still open");
        }
        assert_eq!(view_picture_window_owners(&app)[&(tab, window)], vec![native]);
        open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        assert_eq!(view_picture_window_owners(&app)[&(tab, window)], vec![native], "background designs keep their hidden hosts");
        let _ = live_view_picture_slots(&mut app);
        let background = app.docs.slots.iter().flatten().find(|slot| slot.tab == tab).unwrap();
        assert!(background.navigation.contains_key(&native));
        // A document switch intentionally invalidates its upload payloads, but the
        // liveness pass must preserve the resulting slots while its host is hidden.
        let before = background.navigation[&native].scenes.upload_slots_for_test();
        let _ = live_view_picture_slots(&mut app);
        let background = app.docs.slots.iter().flatten().find(|slot| slot.tab == tab).unwrap();
        for (before, after) in before.iter().zip(background.navigation[&native].scenes.upload_slots_for_test()) {
            assert!(Arc::ptr_eq(before, &after));
        }
    }

    /// Switching tabs drops the cached scenes of the outgoing design's other views, so a background
    /// tab does not keep their CPU copies (#23914); the views keep their place in the design.
    #[test]
    fn switching_tabs_drops_the_outgoing_designs_parked_view_scenes() {
        use std::sync::Arc;
        let mut app = app();
        let tab = app.docs.active_tab();
        let root = app.docs.views.active().id;
        let other = view_duplicate(&mut app, root).unwrap();
        let parked = if app.docs.views.active().id == other { root } else { other };
        let mut look = ViewLook::from_ui(&app.ui);
        let uploads = look.scenes.mark_uploaded_for_test(91);
        app.docs.navigation.insert(parked, look);
        open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        assert_ne!(app.docs.active_tab(), tab, "the new tab is shown");
        let background = app.docs.slots.iter().flatten().find(|slot| slot.tab == tab).unwrap();
        assert!(background.views.get(parked).is_some(), "the view stays in the background design");
        let after = background.navigation[&parked].scenes.upload_slots_for_test();
        for (before, after) in uploads.iter().zip(&after) {
            assert!(!Arc::ptr_eq(before, after), "the background design keeps no scene of its parked view");
        }
    }

    /// What the window keeps to draw a design goes when its tab closes, and the design is freed:
    /// another design comes in, or the last one leaves the start page, behind which none is drawn.
    #[test]
    fn a_closed_design_is_freed() {
        use std::sync::Arc;
        for last in [false, true] {
            let mut h = design_open();
            h.app.preferences.show_home_on_startup = true;
            // Scenes are built as for a GPU, though there is none here.
            h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
                format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
                depth: None,
                samples: 1,
                tess: false,
                oit: false,
                edges: false,
            });
            if !last {
                open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
            }
            // Placed, so that the model in place is a state of its own.
            h.app.run("component.create", json!({"name": "Part"})).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
            let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
            // Lit, and its faces looked up: more is kept of it.
            h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: body.clone() }];
            h.frames(3);
            assert!(crate::dialogs::planar_face(&h.app.session, &body, 0).is_some());
            assert!(!h.app.viewport.blocks.lock().unwrap().is_empty(), "its scene was never built");
            let s = &h.app.session;
            let (model, doc, world) = (Arc::downgrade(&s.model.state()), Arc::downgrade(&s.doc), Arc::downgrade(&s.world_state().unwrap()));
            assert!(!model.ptr_eq(&world));
            let held = || [model.strong_count(), world.strong_count(), doc.strong_count()];
            let tab = h.app.docs.active;
            close(&mut h.app, tab, true);
            assert_eq!(h.app.home.open, last, "only the last design leaves the start page");
            // A worker still at it lets go when it is done.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                h.frame();
                if held() == [0; 3] || std::time::Instant::now() > deadline {
                    break;
                }
            }
            assert_eq!(held(), [0; 3], "its model, placed model or document is held, last: {last}");
            assert!(!last || h.app.viewport.blocks.lock().unwrap().is_empty(), "its scene is held");
        }
    }

    fn app() -> SolveApp {
        SolveApp::new(Session::default(), Services::default())
    }

    /// Each tab keeps its own design, undo, selection and camera; closing asks when there are
    /// unsaved changes; the last tab closing leaves a blank design.
    #[test]
    fn the_tab_strip_overflows_into_a_list_keeping_the_active_tab() {
        assert_eq!(layout(2, 0, 800.0), (0, 2, 220.0));
        let (first, shown, w) = layout(12, 11, 600.0);
        assert!(shown < 12 && w == 90.0);
        assert!((first..first + shown).contains(&11), "the active tab stays visible");
        assert!(shown as f32 * w + 26.0 + 34.0 <= 600.0 + 0.5);
        assert_eq!(layout(12, 0, 600.0).0, 0);
    }

    /// Active and hovered document tabs keep the bar's light text readable in both themes.
    #[test]
    fn title_bar_tabs_keep_their_text_readable_on_hover() {
        fn luminance(c: Color32) -> f32 {
            let c = egui::Rgba::from(c);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
        }
        // egui blends premultiplied colours in gamma space.
        fn over(top: Color32, bottom: Color32) -> Color32 {
            let ch = |t: u8, b: u8| t.saturating_add(((u16::from(b) * u16::from(255 - top.a())) / 255) as u8);
            Color32::from_rgb(ch(top.r(), bottom.r()), ch(top.g(), bottom.g()), ch(top.b(), bottom.b()))
        }
        for t in [Tokens::light(), Tokens::dark()] {
            let r = Rect::from_min_size(pos2(10.0, 5.0), vec2(80.0, 30.0));
            for (active, hovered) in [(false, false), (false, true), (true, false)] {
                let ctx = crate::fonts::test_context();
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| tab_shape(ui.painter(), &t, r, active, hovered));
                out.textures_delta.clear();
                let rects: Vec<_> = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Rect(rect) => Some((rect.clone(), s.clip_rect)),
                        _ => None,
                    })
                    .collect();
                let fill = rects.iter().find(|(rect, _)| rect.fill.a() > 0).map(|(rect, _)| rect.fill).unwrap_or_default();
                let bg = over(fill, t.app_bar);
                let (hi, lo) = (luminance(t.app_bar_text).max(luminance(bg)), luminance(t.app_bar_text).min(luminance(bg)));
                assert!((hi + 0.05) / (lo + 0.05) >= 4.5, "text on a tab (hovered: {hovered}) must stay readable: {bg:?} {t:?}");
                assert!(rects.iter().all(|(rect, _)| rect.stroke.width == 0.0), "tabs have no outline (active: {active})");
            }
        }
    }

    /// Four tabs: the first and third with a part (unsaved), the second and fourth blank.
    fn four_tabs() -> SolveApp {
        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        assert_eq!(a.docs.count(), 4);
        a
    }

    /// #10220: every open design in tab order, the shown one in its place.
    #[test]
    fn open_sessions_lists_every_tab_in_order() {
        let mut a = app();
        assert_eq!(open_sessions(&a).len(), 1);
        let mut a4 = four_tabs();
        switch(&mut a4, 1);
        let uids: Vec<u64> = open_sessions(&a4).iter().map(|s| s.uid).collect();
        assert_eq!(uids.len(), 4);
        assert_eq!(uids.get(1), Some(&a4.session.uid));
        let dirty: Vec<bool> = open_sessions(&a4).iter().map(|s| s.is_dirty()).collect();
        assert_eq!(dirty, [true, false, true, false]);
        a.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        assert!(open_sessions(&a).iter().all(|s| s.is_dirty()));
    }

    /// #3055: Close Other Tabs on the first tab closes the blank fourth, asks about the third
    /// (unsaved), and after Don't Save closes it and the blank second: the first is left, its
    /// part as it was.
    #[test]
    fn close_other_tabs_asks_about_unsaved_ones_and_keeps_the_tab() {
        let mut a = four_tabs();
        let v = control(&mut a, &json!({"action": "close_others", "index": 0}));
        assert_eq!(v["closing"], json!(2), "{v}");
        assert_eq!(a.docs.count(), 3, "the blank fourth closed without asking");
        let v = control(&mut a, &json!({"answer": "dont_save"}));
        assert_eq!(a.docs.count(), 1, "{v}");
        assert!(a.docs.closing.is_none() && a.docs.batch.is_none());
        let volume = a.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 1000.0).abs() < 1e-6, "the first tab's part: {volume}");
    }

    /// #15111: a STEP file opened in a tab and only looked at closes without asking to save,
    /// although it was never saved as a design. Changed, it asks again.
    #[test]
    fn an_opened_step_file_closes_without_asking_until_it_is_changed() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-close-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let step = dir.join("Block.step");
        let mut maker = solidcraft_engine_app::session();
        maker.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        maker.execute("file.export", &json!({"path": step.to_string_lossy()})).unwrap();
        let opened = || {
            let mut s = solidcraft_engine_app::session();
            s.execute("doc.open", &json!({"path": step.to_string_lossy()})).unwrap();
            s
        };
        let mut a = app();
        open_tab(&mut a, opened()).unwrap();
        assert!(a.session.is_dirty() && a.session.path.is_none(), "still a design never saved");
        control(&mut a, &json!({"action": "close", "index": 1}));
        assert_eq!((a.docs.count(), a.docs.closing), (1, None), "closed without asking");

        open_tab(&mut a, opened()).unwrap();
        a.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0]})).unwrap();
        control(&mut a, &json!({"action": "close", "index": 1}));
        assert_eq!((a.docs.count(), a.docs.closing), (2, Some(1)), "a changed import asks first");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #3055: Close All Tabs, and Cancel at the first question: the tabs not closed yet stay.
    /// Close All Tabs on blank designs leaves one blank design.
    #[test]
    fn close_all_tabs_stops_at_cancel_and_ends_on_a_blank_design() {
        let mut a = four_tabs();
        a.preferences.save_prompt_one_at_a_time = true;
        control(&mut a, &json!({"action": "close_all"}));
        assert_eq!((a.docs.count(), a.docs.closing), (3, Some(2)));
        control(&mut a, &json!({"answer": "cancel"}));
        assert_eq!((a.docs.count(), a.docs.closing, a.docs.batch.clone()), (3, None, None), "Cancel keeps the rest");
        control(&mut a, &json!({"action": "close_all"}));
        control(&mut a, &json!({"answer": "dont_save"}));
        control(&mut a, &json!({"answer": "dont_save"}));
        assert_eq!(a.docs.count(), 1);
        assert!(active_is_blank(&a), "all closed: a blank design");
    }

    #[test]
    fn grouped_close_lists_only_targets_and_cancel_keeps_every_tab() {
        let mut a = four_tabs();
        let v = control(&mut a, &json!({"action": "close_all"}));
        assert_eq!(a.docs.count(), 4, "even clean tabs wait for the answer");
        assert_eq!(
            v["save_prompt"],
            json!([
                {"index":0,"name":"Untitled","path":null,"selected":true},
                {"index":2,"name":"Untitled","path":null,"selected":true}
            ])
        );
        control(&mut a, &json!({"save_indices":[2]}));
        assert_eq!(control(&mut a, &json!({}))["save_prompt"][0]["selected"], false);
        control(&mut a, &json!({"answer":"cancel"}));
        assert_eq!(a.docs.count(), 4);
        assert!(dirty(&a, 0) && dirty(&a, 2));
        assert!(a.docs.group.is_none() && a.docs.batch.is_none());
        let v = control(&mut a, &json!({"action":"close_others", "index":0}));
        assert!(v["save_prompt"].is_null(), "one dirty target keeps the original prompt");
        assert_eq!(a.docs.closing, Some(2));
    }

    #[test]
    fn grouped_dont_save_closes_all_and_quit_uses_the_same_prompt() {
        let mut a = four_tabs();
        control(&mut a, &json!({"action":"close_all"}));
        control(&mut a, &json!({"answer":"dont_save"}));
        assert!(active_is_blank(&a) && a.home.open);
        let mut a = four_tabs();
        let v = control(&mut a, &json!({"action":"quit"}));
        assert_eq!(v["save_prompt"].as_array().unwrap().len(), 2);
        control(&mut a, &json!({"answer":"cancel"}));
        assert!(!a.quit_requested && a.docs.count() == 4);
        control(&mut a, &json!({"action":"quit"}));
        control(&mut a, &json!({"answer":"dont_save"}));
        assert!(a.quit_requested && !any_dirty(&a));
    }

    #[test]
    fn grouped_quit_replaces_a_pending_tab_close_with_all_window_designs() {
        for targets in [vec![2], vec![0, 2]] {
            let mut a = four_tabs();
            a.run("solid.box", json!({"length":3,"width":3,"height":3})).unwrap();
            close_many(&mut a, targets);
            assert!(a.docs.closing.is_some());
            let v = control(&mut a, &json!({"action":"quit"}));
            let indices: Vec<_> = v["save_prompt"].as_array().unwrap().iter().map(|row| row["index"].clone()).collect();
            assert_eq!(indices, [json!(0), json!(2), json!(3)]);
            assert_eq!(a.docs.count(), 4, "quitting closes nothing before its answer");
            control(&mut a, &json!({"answer":"dont_save"}));
            assert!(a.quit_requested && !any_dirty(&a));
        }
    }

    #[test]
    fn grouped_row_save_closes_only_its_tab_and_keeps_the_last_row_grouped() {
        let mut h = crate::scenario::Harness::new();
        *h.app = four_tabs();
        let file = h.dir.join("row.solidcraft");
        let to = file.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| Box::pin(std::future::ready(Some(to.clone())))));
        control(&mut h.app, &json!({"action":"close_all", "save_indices":[2]}));
        control(&mut h.app, &json!({"save_row":0}));
        assert_eq!(h.app.docs.count(), 4, "wait for the write");
        crate::file_picker::tick(&mut h.app, &h.ctx);
        crate::save_job::tick(&mut h.app, true);
        assert_eq!(h.app.docs.count(), 3);
        let rows = control(&mut h.app, &json!({}))["save_prompt"].clone();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!((rows[0]["index"].clone(), rows[0]["selected"].clone()), (json!(1), json!(true)));
        assert!(dirty(&h.app, 1));
        let design = solidcraft_engine::io::read_design(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(design.features.len(), 1);
        control(&mut h.app, &json!({"answer":"cancel"}));
        assert_eq!(h.app.docs.count(), 3, "Cancel keeps the remaining tabs");
    }

    /// The browser's storage asks nothing before a file is replaced, so the host is told the
    /// saving design's own files as the dialog is asked for: a tab's menu switches designs and
    /// saves at once.
    #[test]
    fn save_from_a_tab_menu_tells_the_host_that_tabs_own_files() {
        let mut h = crate::scenario::Harness::new();
        let stored = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::<String, Vec<u8>>::new()));
        let (own, taken) = (h.app.services.save_dialog_own.clone(), stored.clone());
        h.app.services.pick_save = Some(Box::new(move |name: &str, _: &[&str]| {
            // As the web app names a file: its own, or one no design has.
            let mut path = format!("/opfs/{name}");
            if taken.borrow().contains_key(&path) && !own.borrow().contains(&path) {
                path = path.replace(".sc", " (2).sc");
            }
            Box::pin(std::future::ready(Some(path)))
        }));
        let writes = stored.clone();
        h.app.services.persist_design = Some(Box::new(move |path, bytes| {
            writes.borrow_mut().insert(path, bytes);
            let (done, reply) = std::sync::mpsc::channel();
            let _ = done.send(Ok(()));
            reply
        }));
        let finish = |h: &mut crate::scenario::Harness| {
            crate::file_picker::tick(&mut h.app, &h.ctx);
            crate::save_job::tick(&mut h.app, true);
        };
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        save_tab(&mut h.app, 0, false);
        finish(&mut h);
        let first = stored.borrow().get("/opfs/Untitled.sc").cloned().expect("the first design is stored");
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        switch(&mut h.app, 0);
        *h.app.services.save_dialog_own.borrow_mut() = vec!["/opfs/Untitled.sc".into()];
        save_tab(&mut h.app, 1, false);
        finish(&mut h);
        assert_eq!(stored.borrow().get("/opfs/Untitled.sc"), Some(&first), "the first design is not written over");
        assert_eq!(h.app.session.path.as_deref(), Some("/opfs/Untitled (2).sc"));
    }

    /// A design saved to a file, then changed in the app and not saved again.
    fn saved_then_changed(h: &mut crate::scenario::Harness) -> std::path::PathBuf {
        let file = h.dir.join("revert.solidcraft");
        h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        h.app.run("file.save_as", json!({"path":file.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter":6})).unwrap();
        assert!(h.app.session.is_dirty());
        file
    }

    #[test]
    fn revert_to_saved_asks_first_and_then_brings_back_the_saved_design() {
        let mut h = crate::scenario::Harness::new();
        let file = saved_then_changed(&mut h);
        let saved = std::fs::read(&file).unwrap();
        assert_eq!(h.app.session.doc.features.len(), 2);
        crate::toolbar::FileAction::Revert.run(&mut h.app);
        assert!(h.app.docs.reverting, "unsaved changes are asked about, not dropped");
        assert_eq!(h.app.session.doc.features.len(), 2, "nothing is reloaded before the answer");
        revert_now(&mut h.app);
        h.settle();
        assert_eq!(h.app.session.doc.features.len(), 1, "the sphere added after the save is gone");
        assert!(!h.app.session.is_dirty() && !h.app.docs.reverting);
        assert_eq!(h.app.docs.count(), 1, "the tab was replaced, not joined by a second one");
        assert_eq!(h.app.session.path.as_deref().map(std::path::Path::new), Some(file.as_path()));
        assert_eq!(std::fs::read(&file).unwrap(), saved, "reverting never writes the file");
    }

    /// A file opened from Finder or a second launch while "Revert?" is up brings its design forward.
    /// The card asked about the one before, so it goes: "Revert" must not drop the other's changes.
    #[test]
    fn the_revert_question_goes_when_an_opened_file_shows_another_design() {
        let mut h = crate::scenario::Harness::new();
        let other = h.dir.join("other.sc");
        h.app.run("solid.sphere", json!({"diameter":2})).unwrap();
        h.app.run("file.save_as", json!({"path":other.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter":3})).unwrap();
        new_tab(&mut h.app);
        saved_then_changed(&mut h);
        crate::toolbar::FileAction::Revert.run(&mut h.app);
        h.frames(2);
        assert!(h.app.docs.reverting, "asked about the design shown");
        h.app.open_chosen_file(&other.to_string_lossy());
        h.settle();
        h.frames(2);
        assert_eq!(h.app.session.path.as_deref().map(std::path::Path::new), Some(other.as_path()), "the file's design is shown");
        assert!(!h.app.docs.reverting, "the card about the design before it is gone");
        assert!(h.app.session.is_dirty() && h.app.session.doc.features.len() == 2, "its changes are kept");
    }

    #[test]
    fn revert_to_saved_without_changes_reloads_what_another_program_wrote() {
        let mut h = crate::scenario::Harness::new();
        let file = h.dir.join("outside.solidcraft");
        h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        h.app.run("file.save_as", json!({"path":file.to_string_lossy()})).unwrap();
        // Another copy of the app adds a second feature to the same file.
        let mut other = solidcraft_engine_app::session();
        other.execute("doc.open", &json!({"path":file.to_string_lossy()})).unwrap();
        other.execute("solid.sphere", &json!({"diameter":9})).unwrap();
        other.execute("file.save_as", &json!({"path":file.to_string_lossy()})).unwrap();
        crate::toolbar::FileAction::Revert.run(&mut h.app);
        assert!(!h.app.docs.reverting, "nothing to lose, so nothing to ask");
        h.settle();
        assert_eq!(h.app.session.doc.features.len(), 2);
        assert_eq!(h.app.docs.count(), 1);
    }

    #[test]
    fn revert_to_saved_preserves_read_only() {
        let mut h = crate::scenario::Harness::new();
        let file = h.dir.join("readonly.solidcraft");
        h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        h.app.run("file.save_as", json!({"path":file.to_string_lossy()})).unwrap();
        h.app.open_path_async_with_options(&file.to_string_lossy(), json!({"read_only": true}));
        h.settle();
        assert!(h.app.session.read_only, "opened read-only");
        crate::toolbar::FileAction::Revert.run(&mut h.app);
        h.settle();
        assert!(h.app.session.read_only, "Revert to Saved keeps the design read-only");
    }

    #[test]
    fn revert_to_saved_is_refused_without_a_file_and_keeps_changes_when_the_file_is_gone() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        assert!(!crate::toolbar::FileAction::Revert.enabled(&h.app), "a design with no file has nothing to revert to");
        crate::toolbar::FileAction::Revert.run(&mut h.app);
        assert!(!h.app.docs.reverting);
        let file = saved_then_changed(&mut h);
        std::fs::remove_file(&file).unwrap();
        revert_now(&mut h.app);
        h.settle();
        let (text, _, error) = h.app.status.clone().expect("a message");
        assert!(error && text.contains("not there"), "{text}");
        assert_eq!(h.app.session.doc.features.len(), 3, "the changes are still in the tab");
        assert_eq!(h.app.docs.count(), 1);
    }

    #[test]
    fn grouped_row_discard_closes_only_its_tab_without_saving() {
        let mut h = crate::scenario::Harness::new();
        *h.app = four_tabs();
        let file = h.dir.join("discard.solidcraft");
        switch(&mut h.app, 0);
        h.app.run("file.save_as", json!({"path":file.to_string_lossy()})).unwrap();
        let before = std::fs::read(&file).unwrap();
        h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        control(&mut h.app, &json!({"action":"close_all", "discard_row":0}));
        assert_eq!(h.app.docs.count(), 3);
        assert_eq!(std::fs::read(file).unwrap(), before);
        assert!(dirty(&h.app, 1));
        assert_eq!(control(&mut h.app, &json!({}))["save_prompt"][0]["index"], 1);
    }

    #[test]
    fn grouped_last_row_finishes_close_or_quit() {
        for quit in [false, true] {
            let mut h = crate::scenario::Harness::new();
            *h.app = four_tabs();
            let file = h.dir.join("last.solidcraft");
            let to = file.to_string_lossy().into_owned();
            h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| Box::pin(std::future::ready(Some(to.clone())))));
            control(&mut h.app, &json!({"action":if quit { "quit" } else { "close_all" }}));
            control(&mut h.app, &json!({"discard_row":2}));
            assert_eq!(h.app.docs.count(), 3);
            control(&mut h.app, &json!({"save_row":0}));
            crate::file_picker::tick(&mut h.app, &h.ctx);
            crate::save_job::tick(&mut h.app, true);
            assert!(h.app.docs.group.is_none() && h.app.docs.closing.is_none());
            assert_eq!(h.app.quit_requested, quit);
            if !quit {
                assert!(active_is_blank(&h.app) && h.app.home.open);
            }
        }
        for quit in [false, true] {
            let mut a = four_tabs();
            close(&mut a, 3, true);
            close(&mut a, 1, true);
            control(&mut a, &json!({"action":if quit { "quit" } else { "close_all" }}));
            control(&mut a, &json!({"discard_row":0}));
            control(&mut a, &json!({"discard_row":0}));
            assert!(a.docs.group.is_none() && a.docs.closing.is_none());
            assert!(active_is_blank(&a));
            assert_eq!(a.quit_requested, quit, "last real tab closes too");
        }
        let mut a = four_tabs();
        close_many(&mut a, vec![0, 2]);
        control(&mut a, &json!({"discard_row":0}));
        control(&mut a, &json!({"discard_row":1}));
        assert_eq!(a.docs.count(), 2, "only the targeted tabs close");
        assert!(a.docs.group.is_none() && a.docs.batch.is_none());
    }

    #[test]
    fn grouped_row_cancelled_picker_or_failed_save_keeps_the_row() {
        for fail in [false, true] {
            let mut h = crate::scenario::Harness::new();
            *h.app = four_tabs();
            let bad = h.dir.join("missing").join("row.solidcraft").to_string_lossy().into_owned();
            h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| Box::pin(std::future::ready(fail.then(|| bad.clone())))));
            let before = control(&mut h.app, &json!({"action":"quit", "save_indices":[2]}));
            control(&mut h.app, &json!({"save_row":0}));
            crate::file_picker::tick(&mut h.app, &h.ctx);
            crate::save_job::tick(&mut h.app, true);
            let after = control(&mut h.app, &json!({}));
            for key in ["save_prompt", "documents", "active", "closing", "quitting", "batch"] {
                assert_eq!(after[key], before[key], "{key}, failed write: {fail}");
            }
            assert!(!h.app.quit_requested);
        }
    }

    #[test]
    fn grouped_save_selected_writes_only_checked_designs() {
        let mut h = crate::scenario::Harness::new();
        *h.app = four_tabs();
        let file = h.dir.join("selected.solidcraft");
        let to = file.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| Box::pin(std::future::ready(Some(to.clone())))));
        control(&mut h.app, &json!({"action":"close_all"}));
        control(&mut h.app, &json!({"save_indices":[2], "answer":"save"}));
        assert_eq!(h.app.docs.count(), 4);
        crate::file_picker::tick(&mut h.app, &h.ctx);
        crate::save_job::tick(&mut h.app, true);
        assert!(active_is_blank(&h.app));
        let design = solidcraft_engine::io::read_design(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(design.features.len(), 1);
        assert_eq!(std::fs::read_dir(&h.dir).unwrap().count(), 1, "only the selected design was saved");
    }

    #[test]
    fn grouped_existing_paths_save_only_selected_and_failure_keeps_tabs() {
        let mut h = crate::scenario::Harness::new();
        *h.app = four_tabs();
        let first = h.dir.join("first.solidcraft");
        let second = h.dir.join("second.solidcraft");
        for (i, file) in [(0, &first), (2, &second)] {
            switch(&mut h.app, i);
            h.app.run("file.save_as", json!({"path":file.to_string_lossy()})).unwrap();
            h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        }
        h.app.services.pick_save = None;
        control(&mut h.app, &json!({"action":"quit"}));
        control(&mut h.app, &json!({"save_indices":[2],"answer":"save"}));
        crate::save_job::tick(&mut h.app, true);
        assert!(h.app.quit_requested);
        for (file, features) in [(&first, 1), (&second, 2)] {
            let design = solidcraft_engine::io::read_design(&std::fs::read(file).unwrap()).unwrap();
            assert_eq!(design.features.len(), features);
        }
        *h.app = four_tabs();
        let bad = h.dir.join("missing").join("bad.solidcraft").to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| Box::pin(std::future::ready(Some(bad.clone())))));
        control(&mut h.app, &json!({"action":"quit"}));
        control(&mut h.app, &json!({"answer":"save"}));
        crate::file_picker::tick(&mut h.app, &h.ctx);
        crate::save_job::tick(&mut h.app, true);
        assert!(!h.app.quit_requested && h.app.docs.quitting.is_none());
        assert_eq!(h.app.docs.count(), 4);
        assert!(dirty(&h.app, 0) && dirty(&h.app, 2));
    }

    #[test]
    fn grouped_later_save_as_cancel_keeps_all_tabs_and_saves_in_order() {
        let mut h = crate::scenario::Harness::new();
        *h.app = four_tabs();
        let file = h.dir.join("first.solidcraft");
        let to = file.to_string_lossy().into_owned();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let picked = calls.clone();
        h.app.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| {
            let answer = (picked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0).then(|| to.clone());
            Box::pin(std::future::ready(answer))
        }));
        control(&mut h.app, &json!({"action":"close_all"}));
        control(&mut h.app, &json!({"answer":"save"}));
        assert_eq!(h.app.docs.active, 0);
        crate::file_picker::tick(&mut h.app, &h.ctx);
        crate::save_job::tick(&mut h.app, true);
        assert_eq!(h.app.docs.active, 2, "second unsaved tab is next");
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(file.exists() && !dirty(&h.app, 0));
        assert!(dirty(&h.app, 2));
        assert_eq!(h.app.docs.count(), 4, "no tabs closed despite the successful first save");
        assert!(h.app.docs.group.is_none() && h.app.docs.batch.is_none() && h.app.docs.closing.is_none());
    }

    #[test]
    fn grouped_prompt_names_select_tabs_and_keyboard_answers() {
        let mut h = crate::scenario::Harness::new();
        *h.app = four_tabs();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        switch(&mut h.app, 0);
        let file = h.dir.join("Bracket.sc");
        h.app.run("file.save_as", json!({"path":file.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        switch(&mut h.app, 1);
        h.app.run("solid.box", json!({"length":8,"width":8,"height":8})).unwrap();
        let second_file = h.dir.join("Housing.sc");
        h.app.run("file.save_as", json!({"path":second_file.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter":4})).unwrap();
        switch(&mut h.app, 3);
        control(&mut h.app, &json!({"action":"close_all"}));
        // Capture the actual confirmation and its font atlas, without needing a window server.
        h.ctx = crate::fonts::test_context();
        h.ctx.enable_accesskit();
        let mut textures = std::collections::HashMap::new();
        let mut output = egui::FullOutput::default();
        // A picture is drawn each frame (#28477): enough frames for all three rows.
        for _ in 0..6 {
            output = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    h.app.logic(ui.ctx());
                    h.app.ui(ui);
                },
            );
            ui_kit::textures_update(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
        }
        h.output = output.platform_output.clone();
        assert!(h.widget("Save changes to 3 designs?").is_some());
        assert!(h.widget("Save Selected").is_some());
        assert!(h.widget("Not saved yet").is_some());
        assert!(h.widget(&file.to_string_lossy()).is_some());
        assert!(h.widget(&second_file.to_string_lossy()).is_some());
        let mut previous_path: Option<Rect> = None;
        for index in 0..3 {
            let name = crate::scenario::rect_of(&format!("save_many:name:{index}")).unwrap();
            let path = crate::scenario::rect_of(&format!("save_many:path:{index}")).unwrap();
            assert!((name.left() - path.left()).abs() < 1.0, "path aligns with the name");
            assert!(path.top() >= name.bottom(), "path is below its own name");
            // The design's picture leads its row, before the name (#28477).
            let preview = crate::scenario::rect_of(&format!("save_many:preview:{index}")).unwrap();
            assert!(preview.right() <= name.left() && preview.height() > name.height(), "the picture is before the name: {preview:?} {name:?}");
            let save = crate::scenario::rect_of(&format!("save_many:save:{index}")).unwrap();
            let discard = crate::scenario::rect_of(&format!("save_many:discard:{index}")).unwrap();
            assert!(save.left() >= name.right(), "row actions follow the name");
            assert!(discard.left() >= save.right(), "Discard follows Save");
            assert!(crate::scenario::rect_of("dialog:window").unwrap().contains_rect(discard), "row actions stay inside the window");
            if let Some(previous) = previous_path {
                assert!(name.top() - previous.bottom() >= Tokens::get().space_8, "designs have breathing room");
            }
            previous_path = Some(path);
        }
        // Every design here has a body, so every row has its picture; the two "Untitled" rows
        // show different ones.
        let previews = &h.app.docs.group.as_ref().unwrap().previews;
        assert_eq!(previews.len(), 3, "a picture for each row");
        assert!(previews.iter().all(|(_, made)| made.is_some()), "each design draws");
        if let Ok(dir) = std::env::var("SOLIDCRAFT_SAVE_MANY_EVIDENCE") {
            let bounds = crate::scenario::rect_of("dialog:window").unwrap().expand(Tokens::get().space_24);
            let image = ui_kit::raster_test_shapes(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures);
            std::fs::create_dir_all(&dir).unwrap();
            image.save(std::path::Path::new(&dir).join("save-many.png")).unwrap();
        }
        h.step(&json!({"click":{"handle":"save_many:name:0"}})).unwrap();
        assert_eq!(h.app.docs.active, 0);
        h.step(&json!({"click":{"handle":"save_many:tick:0"}})).unwrap();
        assert!(!h.app.docs.group.as_ref().unwrap().rows[0].1);
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.docs.count(), 4);
        assert!(h.app.docs.group.is_none());
        control(&mut h.app, &json!({"action":"close_all"}));
        control(&mut h.app, &json!({"save_indices":[]}));
        h.step(&json!({"key":"ArrowLeft"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(active_is_blank(&h.app), "Enter gives Save Selected");
    }

    #[test]
    fn grouped_prompt_twelve_unsaved_designs_stay_on_screen() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for index in 0..12 {
            if index > 0 {
                new_design(&mut h.app);
            }
            h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
        }
        request_quit(&mut h.app);
        for (width, height) in [(1600, 1000), (1024, 600)] {
            h.call("ui.resize", json!({"width":width,"height":height}));
            h.frames(4);
            let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(width as f32, height as f32));
            let window = crate::scenario::rect_of("dialog:window").unwrap();
            assert!(screen.contains_rect(window), "confirmation stays on screen: {window:?} in {screen:?}");
            let list = crate::scenario::rect_of("save_many:list").unwrap();
            let last = crate::scenario::rect_of("save_many:path:11").unwrap();
            assert!(last.bottom() > list.bottom(), "long lists scroll inside the window");
            assert!(window.contains(crate::scenario::handle_at("dialog:ok").unwrap()), "save remains reachable");
        }
    }

    #[test]
    fn grouped_empty_selection_discards_targets_and_keeps_other_tabs() {
        let mut a = four_tabs();
        close_many(&mut a, vec![0, 2, usize::MAX]);
        let bad = control(&mut a, &json!({"save_indices":[1],"answer":"save"}));
        assert!(bad.get("error").is_some());
        let oversized = control(&mut a, &json!({"save_indices":vec![0; MAX_OPEN + 1],"answer":"save"}));
        assert!(oversized.get("error").is_some());
        assert_eq!(a.docs.count(), 4);
        control(&mut a, &json!({"save_indices":[],"answer":"save"}));
        assert_eq!(a.docs.count(), 2);
        assert!(!any_dirty(&a));
    }

    #[derive(Debug)]
    struct DroppedPath(std::path::PathBuf);

    impl egui::DroppedFile for DroppedPath {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }

    fn dropped(files: &[&std::path::Path]) -> Vec<egui::DroppedFileHandle> {
        files.iter().map(|p| std::sync::Arc::new(DroppedPath(p.to_path_buf())) as egui::DroppedFileHandle).collect()
    }

    fn tab_names(app: &SolveApp) -> Vec<String> {
        tabs_info(app).into_iter().map(|(name, _)| name).collect()
    }

    /// Files dragged over the tab bar show where they would open; dropped there, each opens as a
    /// design in a new tab at that place (a mesh too, never inserted into the design shown), and
    /// one that can't be read says so and opens nothing. Dropped elsewhere they do what they did.
    #[test]
    fn files_dropped_on_the_tab_bar_open_in_new_tabs_there() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-tab-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plate = dir.join("plate.sc");
        let mut saved = solidcraft_engine_app::session();
        saved.execute("solid.box", &json!({"length": 40, "width": 30, "height": 2})).unwrap();
        saved.execute("file.save_as", &json!({"path": plate})).unwrap();
        let tetra = dir.join("tetra.stl");
        std::fs::write(&tetra, "solid t\nfacet normal 0 0 -1\n outer loop\n  vertex 0 0 0\n  vertex 0 10 0\n  vertex 10 0 0\n endloop\nendfacet\nfacet normal 0 -1 0\n outer loop\n  vertex 0 0 0\n  vertex 10 0 0\n  vertex 0 0 10\n endloop\nendfacet\nfacet normal -1 0 0\n outer loop\n  vertex 0 0 0\n  vertex 0 0 10\n  vertex 0 10 0\n endloop\nendfacet\nfacet normal 1 1 1\n outer loop\n  vertex 10 0 0\n  vertex 0 10 0\n  vertex 0 0 10\n endloop\nendfacet\nendsolid t\n").unwrap();
        let junk = dir.join("junk.step");
        std::fs::write(&junk, "not a STEP file").unwrap();

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        switch(&mut h.app, 0);
        h.frames(3);
        let at = |h: &mut crate::scenario::Harness, handle: &str| {
            let [x, y] = h.at(&json!({"handle": handle})).unwrap();
            egui::pos2(x as f32, y as f32)
        };
        let between = {
            let (a, b) = (at(&mut h, "tab:design:0"), at(&mut h, "tab:design:1"));
            egui::pos2((a.x + b.x) / 2.0, a.y)
        };
        let place = |h: &crate::scenario::Harness, p: egui::Pos2| crate::app_bar::file_drop_place(&h.ctx, tab_strip_id(h.ctx.viewport_id()), Some(p));
        let hovered = || vec![egui::HoveredFile { path: Some(tetra.clone()), mime: String::new() }];
        crate::scenario::clear_handles();
        h.drag_files(between, hovered(), Vec::new());
        assert_eq!(place(&h, between), Some(1), "between the two tabs");
        assert!(crate::scenario::handle_at("tab:file_drop").is_some(), "and marked there");
        crate::scenario::clear_handles();
        h.drag_files(egui::pos2(700.0, 400.0), hovered(), Vec::new());
        assert_eq!(place(&h, egui::pos2(700.0, 400.0)), None, "not over the 3D view");
        assert!(crate::scenario::handle_at("tab:file_drop").is_none(), "nothing marked there");

        h.drop_files(between, dropped(&[&plate, &tetra, std::path::Path::new("")]));
        h.settle();
        assert_eq!(tab_names(&h.app), ["Untitled", "plate", "tetra", "Untitled"], "both open in order between the tabs");
        assert_eq!(h.app.docs.active, 2, "the last one opened is shown");
        assert_eq!(h.app.session.model.state().bodies.len(), 1, "the mesh is a design of its own");
        switch(&mut h.app, 0);
        assert_eq!(h.app.session.doc.features.len(), 1, "the design that was shown took nothing in");
        assert_eq!(h.app.session.model.state().bodies.len(), 1);

        // The same file again shows its tab instead of opening it twice.
        h.frames(3);
        let first = at(&mut h, "tab:design:0") - vec2(30.0, 0.0);
        h.drop_files(first, dropped(&[&plate]));
        h.settle();
        assert_eq!(h.app.docs.count(), 4, "{:?}", tab_names(&h.app));
        assert_eq!(h.app.docs.active, 1, "plate's own tab is shown");
        switch(&mut h.app, 0);

        // At the end of the strip: unreadable files say so and open nothing.
        h.frames(3);
        let end = at(&mut h, "tab:new") - vec2(14.0, 0.0);
        h.drop_files(end, dropped(&[&junk, &dir.join("missing.stl")]));
        h.settle();
        assert_eq!(h.app.docs.count(), 4, "{:?}", tab_names(&h.app));
        assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
        assert_eq!(h.app.docs.active, 0);
        assert_eq!(h.app.session.doc.features.len(), 1);

        // Dropped on the 3D view, a mesh still goes where it did: into the design shown.
        h.drop_files(egui::pos2(700.0, 400.0), dropped(&[&tetra]));
        h.settle();
        assert_eq!(h.app.docs.count(), 4, "{:?}", tab_names(&h.app));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Creo file with a version number (`plate.prt.3`) is a CAD file wherever it comes from:
    /// dropped on the tab bar it opens in a tab of its own, dropped on the 3D view it goes into the
    /// design shown, and it opens again from the recent files.
    #[test]
    fn a_versioned_creo_file_opens_when_dropped_and_from_the_recent_files() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-creo-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("plate.prt.3");
        std::fs::write(&part, include_bytes!("../../cadmpeg/src/fixtures/creo/closed_plane_intersection_brep.prt")).unwrap();

        let mut h = crate::scenario::Harness::new();
        // A Creo file has import options, asked for first unless the preference is off.
        h.app.preferences.ask_import_options = false;
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(3);
        h.drop_files(egui::pos2(700.0, 400.0), dropped(&[&part]));
        h.settle();
        assert_eq!(h.app.docs.count(), 1, "{:?}", h.app.status);
        assert_eq!(h.app.session.model.state().bodies.len(), 2, "beside the box: {:?}", h.app.status);

        h.frames(3);
        let [x, y] = h.at(&json!({"handle": "tab:new"})).unwrap();
        h.drop_files(egui::pos2(x as f32 - 14.0, y as f32), dropped(&[&part]));
        h.settle();
        assert_eq!(tab_names(&h.app), ["Untitled", "plate"], "{:?}", h.app.status);
        assert_eq!(h.app.session.model.state().bodies.len(), 1);

        let mut h = crate::scenario::Harness::new();
        h.app.preferences.ask_import_options = false;
        let path = part.to_string_lossy().to_string();
        h.app.home.add_recent(&path);
        crate::home::open_recent(&mut h.app, &path);
        h.settle();
        assert_eq!(h.app.session.doc.name, "plate", "{:?}", h.app.status);
        assert_eq!(h.app.session.model.state().bodies.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A tab bar that is no longer drawn takes no drops: its place is read only from the pass it
    /// was last drawn in or the next.
    #[test]
    fn a_tab_bar_not_drawn_takes_no_drops() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        h.frames(3);
        let [x, y] = h.at(&json!({"handle": "tab:design:0"})).unwrap();
        let on_bar = egui::pos2(x as f32, y as f32);
        assert!(crate::app_bar::file_drop_place(&h.ctx, tab_strip_id(h.ctx.viewport_id()), Some(on_bar)).is_some());
        // Passes in which nothing draws the bar.
        for _ in 0..3 {
            h.ctx.run_ui(Default::default(), |_| {}).drop_without_applying_deltas();
        }
        assert_eq!(crate::app_bar::file_drop_place(&h.ctx, tab_strip_id(h.ctx.viewport_id()), Some(on_bar)), None);
    }

    /// `doc.open`'s `tab` over the control channel opens the file in a new tab at that place;
    /// past the last tab it goes at the end, and a place that is no whole number is refused.
    #[test]
    fn doc_open_with_a_tab_place_opens_a_new_tab_there() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-tab-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for name in ["first", "last"] {
            let path = dir.join(format!("{name}.sc"));
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
            s.execute("file.save_as", &json!({"path": path})).unwrap();
            paths.push(path.to_string_lossy().to_string());
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let open = |h: &mut crate::scenario::Harness, path: &str, tab: Value| {
            h.call_queued("engine.execute", json!({"command": "doc.open", "params": {"path": path, "tab": tab}})).0
        };
        let r = open(&mut h, &paths[0], json!(0));
        assert_eq!(r["ok"], true, "{r}");
        h.settle();
        assert_eq!(tab_names(&h.app), ["first", "Untitled"], "a new tab before the design shown, not in its place");
        assert_eq!(h.app.docs.active, 0);
        let r = open(&mut h, &paths[1], json!(u64::MAX));
        assert_eq!(r["ok"], true, "{r}");
        h.settle();
        assert_eq!(tab_names(&h.app), ["first", "Untitled", "last"]);
        for tab in [json!(-1), json!(0.5), json!("1")] {
            let r = open(&mut h, &paths[0], tab.clone());
            assert_eq!(r["ok"], false, "tab {tab}: {r}");
        }
        assert_eq!(h.app.docs.count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `doc.open` given both `tab` and `new_tab: true` opens the file at the place `tab` names, not
    /// after the active tab where `new_tab` alone would put it.
    #[test]
    fn doc_open_with_a_tab_place_and_new_tab_opens_at_the_place() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-tab-and-new-tab-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("first.sc");
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let params = json!({"path": path.to_string_lossy(), "tab": 0, "new_tab": true});
        let r = h.call_queued("engine.execute", json!({"command": "doc.open", "params": params})).0;
        assert_eq!(r["ok"], true, "{r}");
        h.settle();
        assert_eq!(tab_names(&h.app), ["first", "Untitled"], "at the place `tab` names, before the design shown");
        assert_eq!(h.app.docs.active, 0, "the new tab is shown");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A blank design's tab stays when a file is opened beside it at a place: only an open
    /// without a place takes the blank design's place.
    #[test]
    fn a_place_keeps_the_blank_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        open_tab_at(&mut h.app, s, 0).unwrap();
        assert_eq!(tab_names(&h.app), ["Untitled", "Untitled"]);
        assert_eq!(h.app.docs.active, 0, "the new tab is shown");
        assert_eq!(h.app.session.doc.features.len(), 1);
        switch(&mut h.app, 1);
        assert!(h.app.session.doc.features.is_empty(), "the blank design kept its tab");
        open_tab_behind_at(&mut h.app, solidcraft_engine_app::session(), 0).unwrap();
        assert_eq!(h.app.docs.count(), 3);
        assert_eq!(h.app.docs.active, 2, "the shown design is still shown, one place on");
        assert!(h.app.session.doc.features.is_empty());
    }

    /// #3055: a right-click on a tab opens its menu; Close Other Tabs from it keeps that tab.
    #[test]
    fn a_tab_right_clicked_offers_close_others() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        assert_eq!(h.app.docs.count(), 3);
        h.frames(3);
        h.step(&json!({"click": {"handle": "tab:design:1"}, "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "tab_menu:ui.closeOtherTabs"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 1);
    }

    /// The key beside a row of a tab's menus is the key that does what the row does now: with
    /// several views Ctrl+W closes only the view, and keys the user moved are shown where they are.
    #[test]
    fn a_tabs_menus_show_the_keys_that_work() {
        let shown = |views: usize, bound: &[(&str, &str)], click: &str, button: &str, row: &str| {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.custom_titlebar = true;
            h.app.preferences.design_views_as_tabs = true;
            h.call("ui.resize", json!({"width": 1400, "height": 720}));
            for (command, key) in bound {
                crate::keymap::bind(&mut h.app, command, key, true).unwrap();
            }
            for _ in 1..views {
                view_open(&mut h.app, ViewKind::Model, None, false);
            }
            h.frames(3);
            h.step(&json!({"click": {"handle": click}, "button": button})).unwrap();
            h.frames(3);
            let rect = crate::scenario::rect_of(row).unwrap_or_else(|| panic!("no row {row}"));
            let mut texts = Vec::new();
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Text(text) = shape
                        && rect.contains(text.visual_bounding_rect().center())
                    {
                        texts.push(text.galley.text().to_string());
                    }
                });
            }
            // The row's key, when it shows one: every key here has a modifier.
            texts.into_iter().find(|text| text.contains('+')).unwrap_or_default()
        };
        let label = crate::ui_kit::chord_label;
        let close = |views, bound: &[(&str, &str)]| shown(views, bound, "tab:design:0", "right", "tab_menu:ui.closeTab");
        let moved: &[(&str, &str)] = &[("view.home", "Ctrl+Shift+W"), ("tab.view.reopen", "Ctrl+Alt+Y")];
        assert_eq!(
            [
                close(1, &[]),
                close(2, &[]),
                close(2, moved),
                shown(2, moved, "tab:view:1", "right", "tab_menu:design.close"),
                shown(2, &[], "tab:view:1", "right", "tab_menu:design.close"),
                shown(2, moved, "tab:view_new", "left", "tab_menu:plus.reopen"),
                shown(2, &[], "tab:view_new", "left", "tab_menu:plus.reopen"),
            ],
            [label("Ctrl+W"), label("Ctrl+Shift+W"), String::new(), String::new(), label("Ctrl+Shift+W"), label("Ctrl+Alt+Y"), label("Ctrl+Shift+T")],
        );
    }

    /// Save in a tab's menu saves that design to its file, from another tab too (it is shown
    /// first); a design never saved asks where, as File › Save does. Save As always asks, and
    /// the design then lives in the new file.
    #[test]
    fn save_and_save_as_in_a_tabs_menu_save_that_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        let first = h.dir.join("first.sc");
        h.app.run("file.save_as", json!({"path": first})).unwrap();
        h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2})).unwrap();
        assert!(h.app.session.is_dirty());
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.app.run("solid.box", json!({"length": 3, "width": 3, "height": 3})).unwrap();
        h.frames(3);
        let menu = |h: &mut crate::scenario::Harness, tab: usize, row: &str| {
            h.step(&json!({"click": {"handle": format!("tab:design:{tab}")}, "button": "right"})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"handle": format!("tab_menu:{row}")}})).unwrap();
            h.frames(2);
            h.settle();
        };
        // Save on the other tab's menu: that design is shown and written to its own file.
        menu(&mut h, 0, "ui.saveTab");
        assert_eq!(h.app.docs.active, 0);
        assert!(!h.app.session.is_dirty(), "saved");
        assert_eq!(h.app.session.path.as_deref(), first.to_str());
        let on_disk = std::fs::read(&first).unwrap();
        // Save on a design never saved asks where (the scenario's picker answers in its folder).
        menu(&mut h, 1, "ui.saveTab");
        assert_eq!(h.app.docs.active, 1);
        assert!(h.app.session.path.is_some() && !h.app.session.is_dirty(), "saved where the picker said");
        // Save As writes a new file and leaves the old one as it was.
        let before = h.app.session.path.clone();
        switch(&mut h.app, 0);
        h.app.run("component.rename", json!({"component": 0, "name": "Plate Mk2"})).unwrap();
        switch(&mut h.app, 1);
        h.frames(2);
        menu(&mut h, 0, "ui.saveTabAs");
        assert_eq!(h.app.docs.active, 0);
        assert_eq!(h.app.session.path.as_deref(), h.dir.join("Plate Mk2.sc").to_str(), "Save As offers the design's name");
        assert_eq!(std::fs::read(&first).unwrap(), on_disk, "the first file is kept as it was");
        switch(&mut h.app, 1);
        assert_eq!(h.app.session.path, before, "the other design keeps its own file");
        // Over the start page, Save shows the design before it saves it.
        h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4})).unwrap();
        h.app.home.open = true;
        h.frames(2);
        menu(&mut h, 1, "ui.saveTab");
        assert!(!h.app.home.open, "the start page gives way to the design");
        assert!(!h.app.session.is_dirty(), "and it is saved");
    }

    /// Duplicate in a tab's menu opens a copy of that design right after it: the same features
    /// and hidden bodies, named "<name> copy", unsaved, with the same view; the original is
    /// untouched, and an edit in the copy stays in the copy.
    #[test]
    fn duplicate_in_a_tabs_menu_opens_a_copy_after_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        h.app.run("solid.box", json!({"length": 3, "width": 4, "height": 5, "body_name": "Plate"})).unwrap();
        h.app.run("component.rename", json!({"component": 0, "name": "Bracket"})).unwrap();
        h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Spare"})).unwrap();
        h.app.run("browser.visibility", json!({"items": ["Spare"], "visible": false})).unwrap();
        assert!(!h.app.session.body_visible("Spare"), "a body hidden in the original");
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.frames(3);
        switch(&mut h.app, 0);
        h.frames(2);
        let (features, hidden, cam) = (h.app.session.doc.features.clone(), h.app.session.visibility.clone(), h.app.cam);
        // From the other tab's menu: the original is shown first, and the copy lands after it.
        switch(&mut h.app, 1);
        h.frames(2);
        h.step(&json!({"click": {"handle": "tab:design:0"}, "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "tab_menu:ui.duplicateTab"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 3);
        assert_eq!(h.app.docs.active, 1, "the copy is shown, right after its original");
        assert_eq!(h.app.session.doc.name, "Bracket copy");
        assert_eq!(h.app.session.doc.features, features, "the same design");
        assert_eq!(h.app.session.visibility, hidden, "with the same bodies hidden");
        assert!(h.app.session.path.is_none() && h.app.session.is_dirty(), "unsaved: closing it asks first");
        assert_eq!(h.app.cam, cam, "seen from the same view");
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 2, "its bodies are there");
        // An edit in the copy stays in the copy.
        h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Extra"})).unwrap();
        switch(&mut h.app, 0);
        assert_eq!(h.app.session.doc.name, "Bracket");
        assert_eq!(h.app.session.doc.features, features, "the original is untouched");
    }

    /// `ui.documents {"action": "duplicate"}` does what the menu does, for scripts.
    #[test]
    fn the_control_channel_duplicates_a_design() {
        let mut a = app();
        a.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        let v = control(&mut a, &json!({"action": "duplicate", "index": 0}));
        assert_eq!(v["documents"].as_array().map(Vec::len), Some(2));
        assert_eq!(a.docs.active, 1);
        assert_eq!(a.session.doc.name, "Untitled copy");
        // While a close waits on its "save changes?" answer, no copy shifts the tabs it holds.
        a.docs.closing = Some(0);
        control(&mut a, &json!({"action": "duplicate", "index": 0}));
        assert_eq!(a.docs.count(), 2, "no copy while a close is pending");
        a.docs.closing = None;
    }

    /// The menu's Rename edits the design's name in its tab, as a double-click does; on a tab
    /// that isn't shown, that design is shown first. Enter keeps the name.
    #[test]
    fn rename_in_a_tabs_menu_edits_its_name_in_place() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2})).unwrap();
        h.frames(3);
        assert_eq!(h.app.docs.active, 1);
        let other = h.app.docs.slots.first().and_then(Option::as_ref).map(|d| d.session.doc.name.clone()).unwrap();
        for (tab, name) in [(1, "Bracket"), (0, "Hinge")] {
            h.step(&json!({"click": {"handle": format!("tab:design:{tab}")}, "button": "right"})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"handle": "tab_menu:ui.renameTab"}})).unwrap();
            h.frames(2);
            assert_eq!(h.app.docs.active, tab, "the renamed design is the one shown");
            assert!(renaming_tab(&h.app), "its name is being edited in the tab");
            h.step(&json!({"text": name})).unwrap();
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(2);
            assert_eq!(h.app.session.doc.name, name);
            assert!(!renaming_tab(&h.app));
        }
        // Each rename reached its own design only.
        let names: Vec<String> = tabs_info(&h.app).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, vec!["Hinge".to_string(), "Bracket".to_string()]);
        assert_ne!(other, "Hinge");
    }

    /// The menu's Rename is offered whatever the double-click preference says, and Escape keeps
    /// the old name.
    #[test]
    fn rename_in_the_menu_works_with_the_double_click_preference_off() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.tab_double_click_renames = false;
        h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        let before = h.app.session.doc.name.clone();
        h.frames(3);
        h.step(&json!({"click": {"handle": "tab:design:0"}, "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "tab_menu:ui.renameTab"}})).unwrap();
        h.frames(2);
        assert!(renaming_tab(&h.app));
        h.step(&json!({"text": "Discarded"})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.name, before);
        assert!(!renaming_tab(&h.app));
        // Over the start page, Rename shows the design and edits its name.
        h.app.home.open = true;
        h.frames(2);
        h.step(&json!({"click": {"handle": "tab:design:0"}, "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "tab_menu:ui.renameTab"}})).unwrap();
        h.frames(2);
        assert!(!h.app.home.open, "the start page gives way to the design");
        assert!(renaming_tab(&h.app), "its name is being edited in the tab");
    }

    /// Closing a batch through the tab menu must use the same final screen as closing one tab.
    #[test]
    fn close_all_tabs_respects_startup_choice_after_discard_and_on_repeat() {
        for (home, one_at_a_time) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut a = four_tabs();
            a.preferences.show_home_on_startup = home;
            a.preferences.save_prompt_one_at_a_time = one_at_a_time;
            control(&mut a, &json!({"action": "close_all"}));
            assert_eq!(a.docs.closing, Some(if one_at_a_time { 2 } else { 0 }));
            if one_at_a_time {
                answer_prompt(&mut a, Answer::DontSave);
                assert_eq!(a.docs.closing, Some(0));
            }
            answer_prompt(&mut a, Answer::DontSave);
            assert_eq!(a.docs.count(), 1);
            assert!(active_is_blank(&a));
            assert_eq!(a.home.open, home);
            assert!(a.docs.batch.is_none() && a.docs.closing.is_none());
            control(&mut a, &json!({"action": "close_all"}));
            assert_eq!(a.docs.count(), 1);
            assert!(active_is_blank(&a));
            assert_eq!(a.home.open, home);
        }
    }

    #[test]
    fn last_document_and_repeated_untitled_closes_follow_home_preference() {
        for home in [true, false] {
            let mut a = app();
            a.preferences.show_home_on_startup = home;
            for _ in 0..3 {
                close(&mut a, 0, false);
                assert!(active_is_blank(&a));
                assert_eq!(a.home.open, home);
                assert_eq!(a.docs.count(), 1);
                assert!(!a.quit_requested);
            }
            // The explicit Home tab is still available, and quitting is still quitting.
            a.home.open = true;
            assert!(active_is_blank(&a));
            request_quit(&mut a);
            assert!(a.quit_requested);
        }
    }

    #[test]
    fn saving_or_discarding_last_document_returns_to_preferred_screen() {
        for home in [true, false] {
            for answer in [Answer::Save, Answer::DontSave] {
                let mut h = crate::scenario::Harness::new();
                let a = &mut h.app;
                a.preferences.show_home_on_startup = home;
                a.home.open = false;
                let path = h.dir.join("Close preference.solidcraft");
                a.run("solid.box", json!({"length":4,"width":5,"height":6})).unwrap();
                a.run("file.save_as", json!({"path":path.to_string_lossy()})).unwrap();
                a.run("solid.sphere", json!({"diameter":2})).unwrap();
                close(a, 0, false);
                assert_eq!(a.docs.closing, Some(0));
                assert!(!a.home.open);
                answer_prompt(a, answer);
                crate::save_job::tick(a, true);
                assert!(active_is_blank(a));
                assert_eq!(a.home.open, home);
                assert_eq!(a.docs.count(), 1);
                let saved = solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap();
                assert_eq!(saved.features.len(), if matches!(answer, Answer::Save) { 2 } else { 1 });
            }
        }
    }

    #[test]
    fn close_cancellation_and_cancelled_save_as_preserve_last_document() {
        for home in [true, false] {
            let mut a = app();
            a.preferences.show_home_on_startup = home;
            a.home.open = false;
            a.run("solid.box", json!({"length":4,"width":5,"height":6})).unwrap();
            let original = a.session.doc.to_json();
            close(&mut a, 0, false);
            answer_prompt(&mut a, Answer::Cancel);
            assert_eq!(a.session.doc.to_json(), original);
            assert!(a.session.is_dirty() && !a.home.open && a.docs.closing.is_none());
            a.services.pick_save = Some(Box::new(|_: &str, _: &[&str]| Box::pin(std::future::ready(None))));
            close(&mut a, 0, false);
            answer_prompt(&mut a, Answer::Save);
            crate::file_picker::tick(&mut a, &egui::Context::default());
            assert!(!a.file_picker_busy());
            assert_eq!(a.session.doc.to_json(), original);
            assert!(a.session.is_dirty() && !a.home.open && a.docs.closing.is_none());
        }
    }

    /// A middle click on a tab closes it as its × does: at once when it has nothing to save,
    /// after asking when it has.
    #[test]
    fn a_tab_middle_clicked_closes() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        assert_eq!(h.app.docs.count(), 3);
        h.frames(3);
        // The second tab holds unsaved changes: closing it asks first
        h.step(&json!({"click": {"handle": "tab:design:1"}, "button": "middle"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 3);
        assert!(h.app.docs.closing.is_some(), "a design with changes asks before it closes");
        h.call("ui.documents", json!({"answer": "dont_save"}));
        h.frames(2);
        assert_eq!(h.app.docs.count(), 2);
        // The first has nothing to save: it closes at once
        h.step(&json!({"click": {"handle": "tab:design:0"}, "button": "middle"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 1);
        // A middle click on the ×, which lies over the tab and takes its clicks, closes it too
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.frames(3);
        h.step(&json!({"click": {"handle": "tab:close:0"}, "button": "middle"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.count(), 1);
    }

    /// #3187: a tab moved to another place keeps its design, and the active design stays
    /// active wherever it ends up.
    #[test]
    fn a_moved_tab_keeps_its_design_and_the_active_one_stays_active() {
        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        for k in 1..3 {
            open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
            for _ in 0..=k {
                a.run("solid.sphere", json!({"diameter": 4})).unwrap();
            }
        }
        // Tabs hold 1, 2 and 3 features; the third is active.
        let features = |a: &mut SolveApp| {
            let back = a.docs.active;
            let v: Vec<usize> = (0..a.docs.count())
                .map(|i| {
                    switch(a, i);
                    a.session.doc.features.len()
                })
                .collect();
            switch(a, back);
            v
        };
        assert_eq!(features(&mut a), [1, 2, 3]);
        assert_eq!(a.docs.active, 2);
        move_tab(&mut a, 0, 2);
        assert_eq!(features(&mut a), [2, 3, 1]);
        assert_eq!(a.docs.active, 1, "the active design moved over with the others");
        assert_eq!(a.session.doc.features.len(), 3);
        move_tab(&mut a, 1, 0);
        assert_eq!(features(&mut a), [3, 2, 1]);
        assert_eq!(a.docs.active, 0);
        move_tab(&mut a, 0, 9);
        assert_eq!(features(&mut a), [3, 2, 1], "out of range: nothing moves");
        assert_eq!(moved_index(5, 5, 1), 1);
        assert_eq!(drop_slot(0.0, 100.0, &[90.0; 4], 2, 2), 2);
        assert_eq!(drop_slot(240.0, 100.0, &[90.0; 4], 2, 2), 4);
        assert_eq!(drop_slot(9000.0, 100.0, &[90.0; 4], 2, 2), 5);
        // Tabs fit their names: the slots follow the other tabs' own widths.
        assert_eq!(drop_slot(90.0, 0.0, &[80.0, 200.0, 80.0], 0, 0), 0);
        assert_eq!(drop_slot(150.0, 0.0, &[80.0, 200.0, 80.0], 0, 0), 1);
        assert_eq!(drop_slot(260.0, 0.0, &[80.0, 200.0, 80.0], 0, 0), 2);
    }

    /// #8565: Ctrl+Tab shows the tab to the right and Ctrl+Shift+Tab the one to the left, going
    /// round at either end; both are commands with their keys on the Keyboard Shortcuts page, and
    /// `engine.execute` switches the same way. A "save changes?" prompt keeps the tab shown.
    #[test]
    fn ctrl_tab_and_ctrl_shift_tab_go_round_the_design_tabs() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for k in 1..3 {
            open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
            for _ in 0..k {
                h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
            }
        }
        h.frames(2);
        assert_eq!((h.app.docs.active, h.app.session.doc.features.len()), (2, 2));
        let press = |h: &mut crate::scenario::Harness, shift: bool| {
            h.call("ui.key", json!({"key": "Tab", "cmd": true, "shift": shift}));
            h.frames(2);
            (h.app.docs.active, h.app.session.doc.features.len())
        };
        assert_eq!(press(&mut h, false), (0, 0), "after the last tab, the first");
        assert_eq!(press(&mut h, false), (1, 1));
        assert_eq!(press(&mut h, true), (0, 0));
        assert_eq!(press(&mut h, true), (2, 2), "before the first tab, the last");
        // On a Mac, Cmd+Tab switches applications, so the key shown is Control+Tab, which arrives
        // without the command modifier.
        assert_eq!(crate::keymap::display_for(&h.app, "view.next_tab").as_deref(), Some("Ctrl+Tab"));
        assert_eq!(crate::keymap::display_for(&h.app, "view.previous_tab").as_deref(), Some("Ctrl+Shift+Tab"));
        let modifiers = egui::Modifiers { ctrl: true, ..Default::default() };
        h.frame_with(
            [true, false].map(|pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers }).into(),
        );
        h.frames(2);
        assert_eq!(h.app.docs.active, 0, "Control+Tab shows the next tab");
        press(&mut h, true);
        assert_eq!(crate::keymap::effective(&h.app, "view.next_tab").as_deref(), Some("Ctrl+Tab"));
        assert_eq!(crate::keymap::effective(&h.app, "view.previous_tab").as_deref(), Some("Ctrl+Shift+Tab"));
        assert_eq!(h.call("engine.execute", json!({"command": "view.next_tab"}))["ok"], true);
        assert_eq!(h.app.docs.active, 0);
        assert_eq!(h.call("engine.execute", json!({"command": "view.previous_tab"}))["ok"], true);
        assert_eq!(h.app.docs.active, 2);
        control(&mut h.app, &json!({"action": "close"}));
        assert_eq!(h.app.docs.closing, Some(2), "the unsaved design asks first");
        assert_eq!(press(&mut h, false).0, 2, "the asking tab stays shown");
        control(&mut h.app, &json!({"answer": "cancel"}));
        let mut one = app();
        cycle(&mut one, true);
        assert_eq!((one.docs.active, one.docs.count()), (0, 1), "a single design: nothing to go to");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn close_view_groups_stay_in_the_requested_window_and_keep_the_anchor() {
        let mut app = app();
        let root = app.docs.views.active().id;
        let second = app.run("tab.view.open", json!({"kind": "model"})).unwrap()["id"].as_u64().unwrap();
        let third = app.run("tab.view.open", json!({"kind": "model"})).unwrap()["id"].as_u64().unwrap();
        let remote = app.run("tab.view.open", json!({"kind": "model"})).unwrap()["id"].as_u64().unwrap();
        let window = app.run("tab.view.move_to_window", json!({"view": remote, "window": "new"})).unwrap()["window"].as_u64().unwrap();

        assert!(app.run("tab.view.close_right", json!({"id": second, "window": 0})).is_ok());
        assert_eq!(app.docs.views.views().iter().map(|view| view.id).collect::<Vec<_>>(), [root, second]);
        assert!(app.docs.views.get(third).is_none());
        assert!(app.run("tab.view.close_others", json!({"id": second, "window": window})).is_err());
        assert!(app.run("tab.view.close_others", json!({"id": second})).is_ok());
        assert_eq!(app.docs.views.views().iter().map(|view| view.id).collect::<Vec<_>>(), [second]);
        assert_eq!(app.docs.views.window_of(remote), u32::try_from(window).ok());
    }

    #[test]
    fn sheet_views_resolve_real_owners_reuse_locally_and_open_another_view() {
        let mut app = app();
        app.preferences.design_sub_tab_sheets = true;
        app.run("solid.box", json!({"length":10,"width":8,"height":2})).unwrap();
        app.run("drawing.create", json!({})).unwrap();
        let drawing = app.session.drawing("drawing.inspect").unwrap();
        let (owner, sheet) = (drawing.id, drawing.sheets[0].id);
        let subject = crate::sheet_views::subject(owner, sheet);
        assert_eq!(crate::sheet_views::resolve(&app, Some(&subject)).unwrap(), (owner, sheet));
        assert_eq!(crate::sheet_views::resolve(&app, Some(&solidcraft_engine::doc::ids::encode(sheet))).unwrap(), (owner, sheet));
        let original = crate::sheet_views::open_in(&mut app, owner, sheet, false).unwrap();
        assert_eq!(crate::sheet_views::open_in(&mut app, owner, sheet, false).unwrap(), original);
        let another = crate::sheet_views::open_in(&mut app, owner, sheet, true).unwrap();
        assert_ne!(original, another);
        assert_eq!(app.docs.views.get(another).unwrap().subject.as_deref(), Some(subject.as_str()));
        assert!(can_restore(&app.session, ViewKind::Sheet, Some(&subject)));
        assert!(crate::sheet_views::resolve(&app, Some("not-an-id")).is_err());
        let count = app.docs.views.len();
        assert!(app.run("tab.view.open", json!({"kind":"sheet","subject":"missing/sheet"})).is_err());
        assert_eq!(app.docs.views.len(), count);
        assert!(view_close(&mut app, another));
        assert!(app.session.doc.drawing(owner).unwrap().sheets.iter().any(|record| record.id == sheet));
    }

    #[test]
    fn opening_a_sheet_in_a_full_layout_parks_a_card_and_preserves_the_ground() {
        for ground_kind in [ViewKind::Model, ViewKind::Render] {
            let mut app = app();
            app.preferences.design_sub_tab_sheets = false;
            app.run("solid.box", json!({"length":10,"width":8,"height":2})).unwrap();
            app.run("drawing.create", json!({})).unwrap();
            let drawing = app.session.drawing("drawing.inspect").unwrap();
            let (owner, sheet) = (drawing.id, drawing.sheets[0].id);
            assert_eq!(app.docs.views.views().len(), 1, "the disabled preference does not open a Sheet view");
            assert_eq!(app.docs.views.active().kind, ViewKind::Model);
            app.preferences.design_sub_tab_sheets = true;
            let initial = app.docs.views.active().id;
            let ground = if ground_kind == ViewKind::Model { initial } else { app.docs.views.open(ground_kind, None, false) };
            if ground != initial {
                assert!(app.docs.views.close(initial));
            }
            for _ in 1..solidcraft_views::MAX_TILES {
                app.docs.views.open(ViewKind::Model, None, false);
            }
            app.docs.views.activate(ground);
            app.docs.views.set_layout(solidcraft_views::Preset::Grid);
            let before = app.docs.views.tiles().unwrap().views();
            let records = app.docs.views.views().to_vec();
            let opened = crate::sheet_views::open_in(&mut app, owner, sheet, true).unwrap();
            let after = app.docs.views.tiles().unwrap().views();
            assert_eq!(after.len(), solidcraft_views::MAX_TILES);
            assert!(after.contains(&ground) && after.contains(&opened));
            let parked: Vec<_> = before.iter().copied().filter(|id| !after.contains(id)).collect();
            assert_eq!(parked.len(), 1);
            assert_ne!(parked[0], ground);
            for record in records {
                assert_eq!(app.docs.views.get(record.id).unwrap().kind, record.kind);
                assert_eq!(after.contains(&record.id), record.id != parked[0]);
            }
            assert_eq!(app.docs.views.len(), solidcraft_views::MAX_TILES + 1);
            assert_eq!(app.docs.views.active().id, opened);
        }
    }

    /// A design's views: `tab.view.*` open, show, rename, move, close and reopen them (never the
    /// last one), each design keeps its own set, the keys are the commands' defaults, and a sketch
    /// entered anywhere in the app opens its view.
    #[test]
    fn the_views_of_a_design_follow_commands_keys_and_the_app() {
        let mut h = crate::scenario::Harness::new();
        // The classic switcher, which this test's keys cover: since #19655 a focused Sheet view
        // brings the Drawing workspace, where model shortcuts such as Ctrl+Shift+W wait, as on main.
        h.app.preferences.workspace_follows_view = false;
        h.app.preferences.design_views_as_tabs = true;
        h.app.home.open = false;
        let call =
            |h: &mut crate::scenario::Harness, command: &str, params: Value| h.call("engine.execute", json!({"command": command, "params": params}));
        let list = |h: &mut crate::scenario::Harness| -> Vec<(String, String, bool)> {
            let reply = call(h, "tab.view.list", json!({}));
            let views = reply["result"]["views"].as_array().cloned().unwrap_or_default();
            views.iter().map(|v| (v["kind"].as_str().unwrap().into(), v["name"].as_str().unwrap().into(), v["active"] == true)).collect()
        };
        let model = ("model".to_owned(), "Model".to_owned(), true);
        assert_eq!(list(&mut h), std::slice::from_ref(&model), "a new design has its Model view only");
        // Setup only: drawing.create refuses an empty design ("nothing to draw yet"), so the drawing needs a body to show.
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let drawing = h.app.session.drawing("drawing.inspect").unwrap();
        let subject = crate::sheet_views::subject(drawing.id, drawing.sheets[0].id);
        h.app.run("drawing.close", json!({})).unwrap();
        // Setup only: the box and drawing made the design unsaved, and closing an unsaved design asks first; Ctrl+Shift+W below closes it outright.
        h.app.session.mark_saved();
        let opened = call(&mut h, "tab.view.open", json!({"kind": "sheet", "subject": subject}));
        assert_eq!(opened["ok"], true, "{opened}");
        let sheet = opened["result"]["id"].as_u64().unwrap();
        assert_eq!(call(&mut h, "tab.view.open", json!({"kind": "sheet", "subject": subject}))["result"]["id"], sheet, "the same sheet is reused");
        assert_eq!(call(&mut h, "tab.view.open", json!({"kind": "animation"}))["ok"], true);
        assert_eq!(h.app.docs.views.len(), 3);
        assert_eq!(list(&mut h)[2], ("animation".into(), "Animation 1".into(), true));
        // Show one by place, rename it, move it.
        assert_eq!(call(&mut h, "tab.view.activate", json!({"index": 1}))["result"]["id"], sheet);
        assert_eq!(call(&mut h, "tab.view.activate", json!({"index": 9}))["ok"], false);
        assert_eq!(call(&mut h, "tab.view.rename", json!({"name": " Drawing "}))["ok"], true);
        assert_eq!(call(&mut h, "tab.view.rename", json!({"name": "  "}))["ok"], false);
        // Without a name the window starts typing it in the view's own sub-tab (F2 and the menu row do).
        assert_eq!(call(&mut h, "tab.view.rename", json!({}))["ok"], true);
        assert_eq!(h.app.docs.view_rename.as_ref().map(|r| r.text.as_str()), Some("Drawing"));
        assert_eq!(call(&mut h, "tab.view.rename", json!({"id": 999}))["ok"], false);
        h.app.docs.view_rename = None;
        assert_eq!(call(&mut h, "tab.view.move", json!({"from": 1, "to": 0}))["ok"], true);
        assert_eq!(call(&mut h, "tab.view.move", json!({"from": 1, "to": 3}))["ok"], false);
        assert_eq!(list(&mut h)[0], ("sheet".into(), "Drawing".into(), true));
        // Each design has its own set; the badge counts come from them.
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        assert_eq!(view_counts(&h.app), [3, 1]);
        assert_eq!(views_info(&h.app, 0).len(), 3);
        switch(&mut h.app, 0);
        assert_eq!(view_counts(&h.app), [3, 1]);
        assert_eq!(views_info(&h.app, 1).len(), 1);
        // Close, never the last, and bring back.
        let ids: Vec<u64> = views_info(&h.app, 0).iter().map(|(view, _)| view.id).collect();
        assert_eq!(call(&mut h, "tab.view.close", json!({"id": ids[0]}))["ok"], true);
        assert_eq!(call(&mut h, "tab.view.close", json!({"id": 999}))["ok"], false);
        assert_eq!(call(&mut h, "tab.view.reopen", json!({}))["result"]["id"], ids[0]);
        assert_eq!(view_counts(&h.app), [3, 1]);
        for id in &ids[1..] {
            assert_eq!(call(&mut h, "tab.view.close", json!({"id": id}))["ok"], true);
        }
        assert_eq!(call(&mut h, "tab.view.close", json!({}))["ok"], false, "the last view stays");
        assert_eq!(call(&mut h, "tab.view.reopen", json!({}))["ok"], true);
        // Keys: the defaults, Ctrl+W on a view, Alt+1 to show the first one.
        assert_eq!(crate::keymap::effective(&h.app, "tab.view.open").as_deref(), Some("Ctrl+T"));
        assert_eq!(crate::keymap::effective(&h.app, "tab.view.reopen").as_deref(), Some("Ctrl+Shift+T"));
        h.call("ui.key", json!({"key": "T", "cmd": true}));
        assert_eq!(h.app.docs.views.len(), 3, "Ctrl+T opens another view of the active kind");
        h.call("ui.key", json!({"key": "W", "cmd": true}));
        assert_eq!((h.app.docs.views.len(), h.app.docs.count()), (2, 2), "Ctrl+W closes the view, not the design");
        h.call("ui.key", json!({"key": "T", "cmd": true, "shift": true}));
        assert_eq!(h.app.docs.views.len(), 3);
        h.call("ui.key", json!({"key": "1", "alt": true}));
        assert_eq!(h.app.docs.views.active().id, h.app.docs.views.views()[0].id);
        h.call("ui.key", json!({"key": "W", "cmd": true, "shift": true}));
        assert_eq!(h.app.docs.count(), 1, "Ctrl+Shift+W closes the design");
        // Sketch commands edit the current Model without creating a view.
        let before = h.app.docs.views.len();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Sketch1"})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_some());
        let active = h.app.docs.views.active().clone();
        assert_eq!(active.kind, solidcraft_views::ViewKind::Model);
        assert_eq!(h.app.docs.views.len(), before);
        h.app.run("sketch.line", json!({"points": [[0, 0], [20, 10]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.views.active().kind, solidcraft_views::ViewKind::Model);
        assert_eq!(h.app.docs.views.len(), before, "finishing also leaves the view set alone");
        view_activate(&mut h.app, active.id);
        assert!(h.app.session.active_sketch.is_none(), "activating a Model never reopens a sketch");
    }

    /// Two Model views of one design are two angles: each keeps the camera it was left with, and a
    /// new one starts from where the design looks now.
    #[test]
    fn model_views_keep_their_own_angle() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let first = h.app.docs.views.active().id;
        h.app.cam.yaw = 0.25;
        let second = view_open(&mut h.app, ViewKind::Model, None, false);
        assert_ne!(first, second, "a second Model view is opened, not the first reused");
        assert_eq!(h.app.cam.yaw, 0.25, "a new view starts from the angle the design looks from");
        h.app.cam.yaw = 1.5;
        assert!(view_activate(&mut h.app, first));
        assert_eq!(h.app.cam.yaw, 0.25, "the first view comes back at its own angle");
        assert!(view_activate(&mut h.app, second));
        assert_eq!(h.app.cam.yaw, 1.5, "and the second at its own");
        let copy = view_duplicate(&mut h.app, second).unwrap();
        assert_eq!(h.app.cam.yaw, 1.5, "a copy starts at the angle of the view it copies");
        h.app.cam.yaw = -0.5;
        assert!(view_activate(&mut h.app, second));
        assert_eq!(h.app.cam.yaw, 1.5);
        assert!(view_activate(&mut h.app, copy));
        assert_eq!(h.app.cam.yaw, -0.5);
    }

    /// A layout opens the views it needs, and a view standing in for the shown one is drawn from its
    /// own angle and leaves the shown view's as it was.
    #[test]
    fn a_layout_opens_views_and_each_is_drawn_from_its_own_angle() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let first = h.app.docs.views.active().id;
        h.app.cam.yaw = 0.25;
        assert_eq!(view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
        assert!(h.app.docs.views.is_tiled());
        assert_eq!(h.app.docs.views.active().id, first, "the view that was shown stays the focused one");
        let other = h.app.docs.views.tiles().unwrap().views().into_iter().find(|id| *id != first).unwrap();
        let yaw = with_view_look(&mut h.app, other, |app| {
            app.cam.yaw = 2.0;
            app.cam.yaw
        });
        assert_eq!(yaw, 2.0);
        assert_eq!(h.app.cam.yaw, 0.25, "the focused view's angle is back");
        assert!(focus_view(&mut h.app, other));
        assert_eq!(h.app.cam.yaw, 2.0, "the other view kept the angle it was orbited to");
        assert_eq!(view_layout(&mut h.app, solidcraft_views::Preset::Single), 1);
        assert!(!h.app.docs.views.is_tiled());
    }

    #[test]
    fn a_render_tile_keeps_its_camera_when_focused_beside_model() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let model = h.app.docs.views.active().id;
        h.app.cam.yaw = 0.25;
        let render = view_open(&mut h.app, ViewKind::Render, None, false);
        assert!(crate::render_workspace::active(&h.app));
        h.app.cam.yaw = 1.25;
        assert_eq!(view_beside(&mut h.app, Some(model), solidcraft_views::Edge::Left), Some(model));
        assert!(view_activate(&mut h.app, model));
        assert_eq!(h.app.cam.yaw, 0.25);

        crate::render_workspace::with_tile_camera(&mut h.app, |app| {
            assert!(crate::render_workspace::active(app));
            assert_eq!(app.cam.yaw, 1.25);
            app.cam.yaw = 1.75;
        });
        assert!(!crate::render_workspace::active(&h.app));
        assert_eq!(h.app.cam.yaw, 0.25);
        assert!(view_activate(&mut h.app, render));
        assert_eq!(h.app.cam.yaw, 1.75);
        assert!(crate::view_tiles::shown(&h.app));
        assert_eq!(view_layout(&mut h.app, solidcraft_views::Preset::Single), 1);
        assert!(!crate::view_tiles::shown(&h.app));
        assert!(crate::render_workspace::active(&h.app), "maximising keeps the Render workspace");
    }

    /// Each Model view keeps its own section and analysis too, so one design can be inspected two
    /// ways at once; the design itself is the same.
    #[test]
    fn model_views_keep_their_own_analysis() {
        use solidcraft_engine::SurfaceAnalysis;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let first = h.app.docs.views.active().id;
        let second = view_open(&mut h.app, ViewKind::Model, None, false);
        h.app.session.analysis = Some(SurfaceAnalysis::Zebra { stripes: 8.0, light: None });
        h.app.session.colored_components = Some(());
        assert!(view_activate(&mut h.app, first));
        assert!(h.app.session.colored_components.is_none());
        assert_eq!(h.app.session.analysis, None, "the first view never had the analysis");
        h.app.session.analysis = Some(SurfaceAnalysis::Environment);
        assert!(view_activate(&mut h.app, second));
        assert_eq!(h.app.session.analysis, Some(SurfaceAnalysis::Zebra { stripes: 8.0, light: None }));
        assert!(h.app.session.colored_components.is_some());
        assert!(view_activate(&mut h.app, first));
        assert_eq!(h.app.session.analysis, Some(SurfaceAnalysis::Environment));
    }

    #[test]
    fn duplicating_an_inactive_view_copies_its_own_inspection_state() {
        use solidcraft_engine::SurfaceAnalysis;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let source = h.app.docs.views.active().id;
        h.app.session.analysis = Some(SurfaceAnalysis::Zebra { stripes: 7.0, light: None });
        h.app.session.colored_components = Some(());
        let other = view_open(&mut h.app, ViewKind::Model, None, false);
        h.app.session.analysis = Some(SurfaceAnalysis::Environment);
        h.app.session.colored_components = None;
        let copy = view_duplicate(&mut h.app, source).unwrap();
        assert_ne!(copy, source);
        assert_eq!(h.app.session.analysis, Some(SurfaceAnalysis::Zebra { stripes: 7.0, light: None }));
        assert!(h.app.session.colored_components.is_some());
        assert!(view_activate(&mut h.app, other));
        assert_eq!(h.app.session.analysis, Some(SurfaceAnalysis::Environment));
        assert!(h.app.session.colored_components.is_none());
        assert!(view_activate(&mut h.app, copy));
        assert_eq!(h.app.session.analysis, Some(SurfaceAnalysis::Zebra { stripes: 7.0, light: None }));
    }

    #[test]
    fn inspection_snapshots_drop_stale_sampled_geometry_but_keep_requested_settings() {
        use cad_values::Vec3;
        use solidcraft_engine::{IsoPick, SurfaceAnalysis};
        let mut session = solidcraft_engine_app::session();
        session.execute("solid.cylinder", &serde_json::json!({"name": "Cylinder", "radius": 10, "height": 20})).unwrap();
        session.execute("inspect.curvature_comb", &serde_json::json!({"edges": [[10, 0, 20]], "density": 4})).unwrap();
        session.analysis = Some(SurfaceAnalysis::Zebra { stripes: 7.0, light: None });
        session.colored_components = Some(());
        session.isocurves = vec![IsoPick { body: "Body1".into(), at: Vec3::ZERO, count: 4 }];
        let before = session.comb().unwrap();
        let saved = session.inspect();
        session.revision += 1;
        session.set_inspect(saved.clone());
        assert!(std::sync::Arc::ptr_eq(&before, &session.comb().unwrap()), "a view-only revision preserves sampled geometry");
        session.execute("timeline.edit", &serde_json::json!({"feature": "Cylinder", "set": {"radius": "6"}})).unwrap();
        session.set_inspect(saved);
        let comb = session.comb.as_ref().unwrap();
        let reading = session.comb().unwrap();
        assert_ne!(before.teeth, reading.teeth, "a changed document cannot restore old comb teeth");
        assert_eq!(reading.teeth[0].len(), 4);
        assert_eq!(comb.density, 4, "the requested comb settings remain available");
        assert_eq!(comb.picks.len(), 1);
        assert!(session.continuity.is_empty());
        assert_eq!(session.analysis, Some(SurfaceAnalysis::Zebra { stripes: 7.0, light: None }));
        assert!(session.colored_components.is_some());
        assert_eq!(session.isocurves.len(), 1, "face picks are resolved against the current model");
    }

    #[test]
    fn a_background_design_remembers_its_live_model_camera() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_reopen_views = true;
        let path = h.dir.join("background.solidcraft").to_string_lossy().into_owned();
        h.app.session.path = Some(path.clone());
        h.app.cam.yaw = 1.7;
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        let slot = h.app.docs.slots[0].as_mut().unwrap();
        let active = slot.views.active().id;
        slot.views.set_spec(active, solidcraft_viewport::ViewSpec::new(Camera::default()));
        let dir = h.dir.join("view-memory");
        remember_views_in(&h.app, 0, &dir);
        crate::view_memory::wait_for_pending().unwrap();
        let saved = crate::view_memory::recall(&dir, &path).unwrap();
        let views = ViewSet::from_json(&saved).unwrap();
        assert_eq!(views.active().spec.unwrap().camera.yaw, 1.7);
    }

    /// #23271: with "Reopen a design's views next time it opens" on, a design closed and opened
    /// again from its file shows exactly the camera it was closed with: the direction, the zoom
    /// and the centre, also in a new session, where the app frames its first view as the design
    /// comes in. On the desktop the views are kept in a folder; in the browser the page
    /// keeps them in memory for the browser's storage, and closing the last design must not
    /// lose them.
    #[test]
    fn a_design_opened_again_shows_the_camera_it_was_closed_with() {
        // How the design opens: the window's own open (the desktop, and the browser's files window
        // for a design), `doc.open` run as a command (the browser's programs), or read here and now
        // (`open_path_with`: the browser's files that aren't designs).
        for (browser, open) in [(false, "window"), (true, "window"), (true, "command"), (true, "here")] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.design_reopen_views = true;
            if browser {
                use_host_view_memory(&mut h.app, None);
            } else {
                h.app.docs.view_memory = crate::view_memory::Store::Folder(h.dir.join("view-memory"));
            }
            h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
            let path = h.dir.join("closed.sc").to_string_lossy().into_owned();
            h.app.run("file.save_as", json!({"path": path})).unwrap();
            h.settle();
            let camera = Camera { yaw: 2.3, pitch: 0.25, distance: 150.0, target: cad_values::Vec3::new(5.0, -3.0, 8.0), ..h.app.cam };
            h.app.cam = camera;
            h.frames(2);
            close(&mut h.app, 0, false);
            crate::view_memory::wait_for_pending().unwrap();
            h.settle();
            assert_ne!(h.app.session.path.as_deref(), Some(path.as_str()), "closed");
            assert_eq!(view_memory_changed(&h.app), browser, "the browser's page has views to keep");
            // As in a new session: the app frames its first view in the frame the design lands in.
            match open {
                "command" => {
                    h.app.fitted = false;
                    crate::control::execute(&mut h.app, "doc.open", json!({"path": path})).unwrap();
                }
                "here" => {
                    h.app.fitted = false;
                    h.app.open_path_with(&path, &Default::default()).unwrap();
                }
                _ => h.app.open_path_async(&path),
            }
            for _ in 0..2000 {
                if h.app.session.path.as_deref() == Some(path.as_str()) {
                    break;
                }
                h.app.fitted = false;
                h.frame();
            }
            h.settle();
            h.frames(3);
            assert_eq!(h.app.session.path.as_deref(), Some(path.as_str()), "opened again");
            let shown = h.app.cam;
            assert_eq!(
                (shown.yaw, shown.pitch, shown.distance, shown.target),
                (camera.yaw, camera.pitch, camera.distance, camera.target),
                "browser: {browser}, open: {open}"
            );
        }
    }

    /// A part file starts on the MODEL tab in modelling (`file_kind_start`), but not over a view the
    /// person asked for: a `--view` start view, or a restored active view other than Model, stays
    /// shown and keeps the tab it found, with the workspace following the view. A Model view asked
    /// for (restored or `--view model`) still starts the part (#30272 skipped every restore). The
    /// same holds when the workspace does not follow the view: leaving Render shows Model there too.
    #[test]
    fn a_files_kind_start_never_overrides_a_start_view_or_restored_views() {
        let open_with = |follows: bool, start_view: Option<&str>, remembered: Option<ViewKind>| {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.design_reopen_views = true;
            h.app.preferences.workspace_follows_view = follows;
            h.app.ui.tab = "INSPECT".into();
            let path = h.dir.join("plate.scprt").to_string_lossy().into_owned();
            h.app.session.path = Some(path.clone());
            if let Some(kind) = remembered {
                let mut saved = ViewSet::new();
                saved.open(kind, None, false);
                h.app.docs.view_memory.remember(&path, saved.to_json()).unwrap();
                crate::view_memory::wait_for_pending().unwrap();
            }
            if let Some(view) = start_view {
                crate::new_window::set_start_view(view);
            }
            design_opened(&mut h.app, &path);
            h.frames(2);
            let shown = (h.app.docs.views.active().kind, h.app.ui.tab.clone());
            // nothing left over for another test
            let _ = crate::new_window::take_start_view();
            shown
        };
        let open = |start_view: Option<&str>, remembered: Option<ViewKind>| open_with(true, start_view, remembered);
        assert_eq!(open(None, None), (ViewKind::Model, "MODEL".to_string()), "a part starts modelling");
        let (kind, tab) = open(Some("render"), None);
        assert_eq!(kind, ViewKind::Render, "--view render stays");
        assert_ne!(tab, "MODEL", "the part's start did not run over the start view");
        let (kind, tab) = open(None, Some(ViewKind::Render));
        assert_eq!(kind, ViewKind::Render, "the Render view it was closed with stays");
        assert_ne!(tab, "MODEL", "the part's start did not run over the restored Render view");
        assert_eq!(open(None, Some(ViewKind::Model)), (ViewKind::Model, "MODEL".to_string()), "a restored Model view still starts the part");
        assert_eq!(open(Some("model"), None), (ViewKind::Model, "MODEL".to_string()), "--view model still starts the part");
        // With the workspace not following the view, entering modelling still leaves the Render
        // view for Model, so the restored Render view keeps the part from starting there too.
        let (kind, tab) = open_with(false, None, Some(ViewKind::Render));
        assert_eq!(kind, ViewKind::Render, "follows-view off: the restored Render view stays");
        assert_ne!(tab, "MODEL", "follows-view off: the part's start did not run over it");
    }

    /// An assembly file opened behind another tab gets Assemble mode, so its tab shows it when
    /// brought forward, with Reopen views on and views remembered for it (#30272 skipped it).
    #[test]
    fn an_assembly_opened_behind_another_tab_starts_in_assemble_mode() {
        for remembered in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.design_reopen_views = true;
            let path = h.dir.join("frame.scasm").to_string_lossy().into_owned();
            if remembered {
                let mut saved = ViewSet::new();
                saved.open(ViewKind::Model, None, false);
                h.app.docs.view_memory.remember(&path, saved.to_json()).unwrap();
                crate::view_memory::wait_for_pending().unwrap();
            }
            let mut incoming = solidcraft_engine_app::session();
            incoming.path = Some(path.clone());
            open_tab_behind(&mut h.app, incoming).unwrap();
            design_opened(&mut h.app, &path);
            assert!(!h.app.session.assembling(), "the design shown is left as it is");
            assert!(session_at(&h.app, &path).is_some_and(Session::assembling), "the assembly behind is in Assemble mode (remembered: {remembered})");
        }
    }

    #[test]
    fn remembered_background_views_apply_their_camera_when_first_shown() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_reopen_views = true;
        let path = h.dir.join("restored.solidcraft").to_string_lossy().into_owned();
        let mut incoming = solidcraft_engine_app::session();
        incoming.path = Some(path.clone());
        open_tab_behind(&mut h.app, incoming).unwrap();
        let mut saved = ViewSet::new();
        let id = saved.open(ViewKind::Model, None, false);
        let camera = Camera { yaw: 2.3, pitch: 0.4, ..Camera::default() };
        saved.set_spec(id, solidcraft_viewport::ViewSpec::new(camera));
        let dir = h.dir.join("view-memory");
        crate::view_memory::remember(&dir, &path, saved.to_json()).unwrap();
        let before = h.app.cam;
        restore_views_in(&mut h.app, &path, &dir);
        assert_eq!(h.app.cam, before, "a background restore leaves the shown design alone");
        switch(&mut h.app, 1);
        assert_eq!(h.app.docs.views.active().id, id);
        assert_eq!(h.app.cam, camera, "the first selection uses the remembered camera, not Fit");
    }

    #[test]
    fn view_rename_is_available_with_one_view_and_with_the_default_switcher() {
        for many in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.design_views_as_tabs = false;
            if many {
                view_open(&mut h.app, ViewKind::Model, None, false);
            }
            h.frames(2);
            h.app.run("tab.view.rename", json!({})).unwrap();
            h.frames(3);
            assert!(crate::scenario::handle_at("tab:rename").is_some(), "the switcher exposes the rename field");
            h.step(&json!({"text": "Inspection"})).unwrap();
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(2);
            assert_eq!(h.app.docs.views.active().name, "Inspection");
        }
    }

    #[test]
    fn right_click_on_a_view_tab_opens_only_the_tab_menu() {
        // Both strips: the classic design pill and the clear view tabs.
        for clear in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.design_views_as_tabs = true;
            h.app.preferences.clear_view_tabs = clear;
            view_open(&mut h.app, ViewKind::Model, None, false);
            h.call("ui.resize", json!({"width": 1920, "height": 720}));
            h.frames(3);
            h.step(&json!({"click": {"handle": "tab:view:1"}, "button": "right"})).unwrap();
            h.frames(3);
            assert!(crate::scenario::handle_at("menu:view.close").is_some(), "clear {clear}: the tab menu opens");
            assert!(
                !matches!(h.app.menu.target, crate::context_menu::Target::AppBar { .. }),
                "clear {clear}: the app bar's Customize menu must not open over the tab menu"
            );
            // Empty app bar space still opens Customize App Bar.
            h.step(&json!({"key": "Escape"})).unwrap();
            h.frames(2);
            h.step(&json!({"click": [1000, 17], "button": "right"})).unwrap();
            h.frames(3);
            assert_eq!(h.app.menu.target, crate::context_menu::Target::AppBar { id: None }, "clear {clear}");
            assert!(crate::scenario::handle_at("menu:view.close").is_none(), "clear {clear}");
        }
    }

    #[test]
    fn view_popups_never_follow_an_index_into_another_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_views_as_tabs = true;
        view_open(&mut h.app, ViewKind::Model, None, false);
        h.frames(3);
        let [x, y] = h.at(&json!({"handle": "tab:view:0"})).unwrap();
        let pos = egui::pos2(x as f32, y as f32);
        h.app.synthetic.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE },
            egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        h.frames(3);
        assert!(crate::scenario::handle_at("menu:view.close").is_some());
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at("menu:view.close").is_none(), "the old design's popup is discarded");
        assert_eq!(h.app.docs.views.len(), 1);
    }

    /// The Layout page's "Design tabs" choices govern the views: a kind kept out of sub-tabs is
    /// entered in the view shown, and reuse off opens a second view of the same subject.
    #[test]
    fn design_tab_preferences_decide_which_views_open() {
        let mut h = crate::scenario::Harness::new();
        // The classic switcher, which this test covers: since #19655 the default lets the focused
        // view choose the workspace (`workspace_follows_view`).
        h.app.preferences.workspace_follows_view = false;
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Sketch1"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_some(), "the sketch is entered");
        assert_eq!(h.app.docs.views.len(), 1, "but without a sub-tab");
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.preferences.design_sub_tab_sheets = false;
        let model = h.app.docs.views.active().id;
        assert_eq!(view_open(&mut h.app, ViewKind::Sheet, Some("d1".into()), true), model, "the view shown stays");
        assert_eq!(h.app.docs.views.len(), 1);
        h.app.preferences.design_sub_tab_sheets = true;
        let first = view_open(&mut h.app, ViewKind::Sheet, Some("d1".into()), true);
        assert_eq!(view_open(&mut h.app, ViewKind::Sheet, Some("d1".into()), true), first, "reuse on");
        h.app.preferences.design_reuse_views = false;
        assert_ne!(view_open(&mut h.app, ViewKind::Sheet, Some("d1".into()), true), first, "reuse off");
        assert_eq!(h.app.docs.views.len(), 3);
    }

    /// The owner's ask: by default a design tab shows no view switcher while the design has its one
    /// view, and entering a sketch or Render stays in that view, so the tab looks as it did before
    /// design views. The switcher shows once the user opens a second view, with "Show the design
    /// view switcher" on (even for one view), and views
    /// as tabs keeps its sub-tabs and the tab's + for a new view.
    #[test]
    fn a_design_tab_shows_no_view_switcher_until_it_has_a_second_view() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        let switcher = |h: &mut crate::scenario::Harness| {
            h.frames(3);
            crate::scenario::rect_of("tab:switcher").is_some()
        };
        assert!(!h.app.preferences.show_design_view_switcher && !h.app.preferences.design_views_as_tabs, "both off by default");
        assert!(!switcher(&mut h), "one view: no switcher");
        assert!(crate::scenario::handle_at("tab:design:0").is_some(), "the strip is drawn");
        // #19659 (owner-approved): a single-view design tab shows its + for a new view.
        assert!(crate::scenario::handle_at("tab:view_new").is_some(), "but the tab's + for a new view is there");
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Sketch1"})).unwrap();
        h.frames(2);
        assert!(h.app.session.active_sketch.is_some(), "the sketch is entered");
        assert_eq!(h.app.docs.views.len(), 1, "in the view shown");
        assert!(!switcher(&mut h), "still no switcher while sketching");
        h.app.run("sketch.line", json!({"points": [[0, 0], [20, 10]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        assert!(!switcher(&mut h), "nor after Finish Sketch");
        // The preference brings the switcher back for one view; sketching stays in it.
        h.app.preferences.show_design_view_switcher = true;
        assert!(switcher(&mut h), "the preference shows it for one view");
        h.app.run("sketch.create", json!({"plane": "XZ", "name": "Sketch2"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.views.len(), 1, "the switcher does not turn sketch mode into a view");
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(2);
        h.app.preferences.show_design_view_switcher = false;
        assert!(!switcher(&mut h), "one Model still needs no switcher");
        view_open(&mut h.app, ViewKind::Model, None, false);
        assert!(switcher(&mut h), "a second view shows it with the preference off");
        // Views as tabs: sub-tabs, no switcher, whatever the preference (on a bar with room for them;
        // a narrow one falls back to the switcher).
        h.call("ui.resize", json!({"width": 1920, "height": 1080}));
        h.app.preferences.design_views_as_tabs = true;
        assert!(!switcher(&mut h), "views as tabs draws sub-tabs instead");
        assert!(crate::scenario::rect_of("tab:view:0").is_some(), "the sub-tabs are drawn");
        h.app.preferences.show_design_view_switcher = true;
        assert!(!switcher(&mut h));
        // Back to one view with both off: no switcher again; a view opened with Ctrl+T shows it.
        h.app.preferences.design_views_as_tabs = false;
        h.app.preferences.show_design_view_switcher = false;
        let first = h.app.docs.views.views()[0].id;
        view_close_others(&mut h.app, first);
        assert!(!switcher(&mut h), "one view again");
        h.app.preferences.design_views_as_tabs = true;
        assert!(!switcher(&mut h));
        assert!(crate::scenario::handle_at("tab:view_new").is_some(), "views as tabs keeps the tab's + for a new view");
        h.app.preferences.design_views_as_tabs = false;
        h.call("ui.key", json!({"key": "T", "cmd": true}));
        assert_eq!(h.app.docs.views.len(), 2, "Ctrl+T still opens another view");
        assert!(switcher(&mut h), "and the switcher shows");
    }

    /// Sketch lifecycle commands change features, never the Model views or their reopen history.
    #[test]
    fn sketch_lifecycle_keeps_the_current_model_view() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_views_as_tabs = true;
        let model = h.app.docs.views.active().id;
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Sketch1"})).unwrap();
        h.frames(2);
        let sketch = h.app.session.active_sketch.unwrap();
        assert_eq!(h.app.docs.views.active().id, model);
        h.app.run("sketch.line", json!({"points": [[0, 0], [20, 10]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.views.len(), 1);
        h.app.run("sketch.edit", json!({"sketch": sketch})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.views.active().id, model);
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Sketch2"})).unwrap();
        h.frames(2);
        h.app.run("sketch.cancel", json!({})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.views.len(), 1);
        assert_eq!(h.app.docs.views.active().id, model);
        assert!(!h.app.docs.views.can_reopen(), "no sketch tab enters the closed stack");
        for _ in 0..12 {
            if h.app.session.doc.features.iter().all(|feature| feature.name != "Sketch1") {
                break;
            }
            h.app.run("edit.undo", json!({})).unwrap();
            h.frames(2);
        }
        assert!(h.app.session.doc.features.iter().all(|feature| feature.name != "Sketch1"));
        assert_eq!(h.app.docs.views.len(), 1);
        assert_eq!(h.app.docs.views.active().id, model);
    }

    /// A design that reopens on its drawing's sheet takes clicks on that sheet straight away: the
    /// restored sheet is the focused view, as when it is opened by hand, not the Model view shown
    /// before the open. A stale focus left the Dimension tool, text and views ignoring every click
    /// until a command ran.
    #[test]
    fn a_design_reopened_on_its_sheet_has_the_sheet_focused() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-documents-sheet-focus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.design_reopen_views = true;
        let path = solidcraft_engine::io::vfs::temp_dir().join("solidcraft-sheet-focus.scd").to_string_lossy().into_owned();
        h.app.session.path = Some(path.clone());
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 5})).unwrap();
        let drawing = h.app.run("drawing.create", json!({})).unwrap();
        let drawing_id = h.app.session.open_drawing.unwrap();
        let sheet = solidcraft_engine::doc::ids::decode(drawing["sheets"][0]["id"].as_str().unwrap()).unwrap();
        let page = view_open(&mut h.app, ViewKind::Sheet, Some(crate::sheet_views::subject(drawing_id, sheet)), false);
        h.frames(2);
        assert_eq!(h.app.docs.views.active().id, page);
        remember_views_in(&h.app, 0, &dir);
        crate::view_memory::wait_for_pending().unwrap();
        // As when the app starts: one Model view, and it is the focused one.
        h.app.docs.views = ViewSet::new();
        crate::sketch_view::sync(&mut h.app).unwrap();
        let model = h.app.docs.views.active().id;
        assert_eq!(h.app.session.view_context.focused(), model);
        restore_views_in(&mut h.app, &path, &dir);
        let shown = h.app.docs.views.active().clone();
        assert_eq!(shown.kind, ViewKind::Sheet, "the design reopens on its sheet");
        assert_ne!(shown.id, model);
        assert_eq!(h.app.session.view_context.focused(), shown.id, "the reopened sheet is the focused view");
        h.frames(2);
        assert_eq!(h.app.session.view_context.focused(), shown.id, "and stays so with no command run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With "Reopen a design's views" on, a saved design's views come back when it opens again:
    /// those that can still be shown, nothing from a stale memory, and nothing at all when the
    /// preference is off.
    #[test]
    fn a_design_gets_its_remembered_views_back_when_the_preference_is_on() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-documents-views-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.show_design_view_switcher = true;
        let path = solidcraft_engine::io::vfs::temp_dir().join("solidcraft-remembered.scd").to_string_lossy().into_owned();
        h.app.session.path = Some(path.clone());
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Sketch1"})).unwrap();
        h.frames(2);
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(2);
        view_open(&mut h.app, ViewKind::Model, None, false);
        view_open(&mut h.app, ViewKind::Sheet, Some("d1".into()), true);
        let model = h.app.docs.views.views()[0].id;
        view_activate(&mut h.app, model);
        assert_eq!(h.app.docs.views.len(), 3);
        remember_views_in(&h.app, 0, &dir);
        crate::view_memory::wait_for_pending().unwrap();
        assert!(!dir.exists(), "off: nothing is kept");
        h.app.preferences.design_reopen_views = true;
        view_collapse(&mut h.app, true);
        remember_views_in(&h.app, 0, &dir);
        crate::view_memory::wait_for_pending().unwrap();
        h.app.docs.views = ViewSet::new();
        h.app.preferences.design_reopen_views = false;
        restore_views_in(&mut h.app, &path, &dir);
        assert_eq!(h.app.docs.views.len(), 1, "off: nothing comes back");
        h.app.preferences.design_reopen_views = true;
        restore_views_in(&mut h.app, &path, &dir);
        let kinds: Vec<ViewKind> = h.app.docs.views.views().iter().map(|view| view.kind).collect();
        assert_eq!(kinds, [ViewKind::Model, ViewKind::Model], "the sheet has no workspace yet");
        assert_eq!(h.app.docs.views.active().kind, ViewKind::Model);
        assert!(h.app.docs.views.collapsed(), "folded sub-tabs come back folded");
        // Legacy remembered Sketch tabs are removed without changing design features.
        let stale = json!({"views": [{"id": 7, "kind": "sketch", "name": "Sketch 1", "subject": "987654"}], "active": 7});
        crate::view_memory::remember(&dir, &path, stale).unwrap();
        restore_views_in(&mut h.app, &path, &dir);
        assert_eq!(h.app.docs.views.len(), 1);
        assert_eq!(h.app.docs.views.active().kind, ViewKind::Model);
        assert!(h.app.session.doc.features.iter().any(|feature| feature.name == "Sketch1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The chevron right after a design's + folds its sub-tabs into its tab and shows them again;
    /// `tab.view.collapse` does the same (toggling without `collapsed`), `tab.view.list` says
    /// which, a new view shows them again, and each design keeps its own.
    #[test]
    fn the_chevron_and_the_command_fold_a_designs_sub_tabs() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.app.preferences.design_views_as_tabs = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        let call =
            |h: &mut crate::scenario::Harness, command: &str, params: Value| h.call("engine.execute", json!({"command": command, "params": params}));
        assert_eq!(call(&mut h, "tab.view.open", json!({"kind": "animation"}))["ok"], true);
        h.frames(2);
        assert!(crate::scenario::rect_of("tab:view:1").is_some(), "the sub-tabs are shown");
        h.step(&json!({"click": {"handle": "tab:view_collapse"}})).unwrap();
        h.frames(2);
        assert!(h.app.docs.views.collapsed());
        assert!(crate::scenario::rect_of("tab:view:1").is_none(), "folded: no sub-tabs");
        assert!(crate::scenario::rect_of("tab:view_collapse").is_some(), "the chevron stays to show them again");
        assert_eq!(call(&mut h, "tab.view.list", json!({}))["result"]["collapsed"], true);
        h.step(&json!({"click": {"handle": "tab:view_collapse"}})).unwrap();
        h.frames(2);
        assert!(!h.app.docs.views.collapsed() && crate::scenario::rect_of("tab:view:1").is_some(), "shown again");
        // The command: toggling, then as asked.
        assert_eq!(call(&mut h, "tab.view.collapse", json!({}))["result"]["collapsed"], true);
        assert_eq!(call(&mut h, "tab.view.collapse", json!({"collapsed": true}))["result"]["collapsed"], true);
        assert_eq!(call(&mut h, "tab.view.collapse", json!({"collapsed": false}))["result"]["collapsed"], false);
        assert_eq!(call(&mut h, "tab.view.collapse", json!({"collapsed": "yes"}))["ok"], false);
        // A view added shows them again.
        call(&mut h, "tab.view.collapse", json!({"collapsed": true}));
        call(&mut h, "tab.view.open", json!({"kind": "render"}));
        assert!(!h.app.docs.views.collapsed(), "a new view shows the sub-tabs");
        // Each design keeps its own: folding the first leaves the second as it was.
        call(&mut h, "tab.view.collapse", json!({"collapsed": true}));
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        assert!(!views_collapsed(&h.app, 1));
        switch(&mut h.app, 0);
        assert!(views_collapsed(&h.app, 0) && !views_collapsed(&h.app, 1));
    }

    #[test]
    fn passive_native_presentation_preserves_pending_recalled_root_framing() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.design_reopen_views = true;
        let root = h.app.docs.active_tab();
        let path = h.dir.join("background.solidcraft").to_string_lossy().into_owned();
        let mut session = solidcraft_engine_app::session();
        session.path = Some(path.clone());
        open_tab_behind(&mut h.app, session).unwrap();
        let background = h.app.docs.slots[1].as_ref().unwrap().tab;
        let mut recalled = ViewSet::new();
        let view = recalled.active().id;
        let camera = Camera { yaw: 0.71, pitch: 0.23, fov: 0.52, up: solidcraft_viewport::UpAxis::Y, ..Camera::default() };
        recalled.set_spec(view, solidcraft_viewport::ViewSpec::new(camera));
        crate::view_memory::remember(&h.dir, &path, recalled.to_json()).unwrap();
        restore_views_in(&mut h.app, &path, &h.dir);
        assert!(h.app.docs.slots[1].as_ref().unwrap().restore_views);

        // Native child painting passively presents its design before swapping in
        // the child host. Parking the root must preserve its recalled camera.
        assert!(select_tab(&mut h.app, background));
        assert!(h.app.docs.restore_views);
        assert_eq!(h.app.cam.yaw, camera.yaw);
        assert_eq!(h.app.cam.fov, camera.fov);
        assert!(h.app.ui.perspective);
        assert_eq!(h.app.ui.up_axis, camera.up);
        park_active_look(&mut h.app);
        show_active_look(&mut h.app);
        assert!(select_tab(&mut h.app, root));
        assert!(h.app.docs.slots[1].as_ref().unwrap().restore_views);
        let saved = h.app.docs.slots[1].as_ref().unwrap().views.active().spec.unwrap().camera;
        assert_eq!((saved.yaw, saved.pitch, saved.fov), (camera.yaw, camera.pitch, camera.fov));

        switch(&mut h.app, 1);
        assert!(!h.app.docs.restore_views);
        assert_eq!((h.app.cam.yaw, h.app.cam.pitch, h.app.cam.fov), (camera.yaw, camera.pitch, camera.fov));
        assert!(h.app.ui.perspective);
        assert_eq!(h.app.ui.up_axis, camera.up);
    }

    #[test]
    fn model_and_render_recall_initializes_projection_and_up_axis_once() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.design_reopen_views = true;
        h.app.preferences.workspace_follows_view = true;
        let path = h.dir.join("projection.solidcraft").to_string_lossy().into_owned();
        h.app.session.path = Some(path.clone());
        for kind in [ViewKind::Model, ViewKind::Render] {
            for fov in [0.0, 0.52] {
                let mut recalled = ViewSet::new();
                let id = recalled.open(kind, None, true);
                let camera = Camera { fov, up: solidcraft_viewport::UpAxis::Y, ..Camera::default() };
                recalled.set_spec(id, solidcraft_viewport::ViewSpec::new(camera));
                crate::view_memory::remember(&h.dir, &path, recalled.to_json()).unwrap();
                h.app.ui.perspective = fov == 0.0;
                h.app.ui.up_axis = solidcraft_viewport::UpAxis::Z;
                restore_views_in(&mut h.app, &path, &h.dir);
                assert_eq!(h.app.docs.views.active().kind, kind);
                assert_eq!(h.app.ui.perspective, fov > 0.0);
                assert_eq!(h.app.ui.up_axis, camera.up);
                assert_eq!((h.app.cam.fov, h.app.cam.up), (camera.fov, camera.up));
                // The next navigation click precedes the frame that updates cam.
                h.app.ui.perspective = fov == 0.0;
                h.app.ui.up_axis = solidcraft_viewport::UpAxis::Z;
                let view = h.app.docs.views.active().clone();
                show_look(&mut h.app, &view);
                assert_eq!(h.app.ui.perspective, fov == 0.0);
                assert_eq!(h.app.ui.up_axis, solidcraft_viewport::UpAxis::Z);
            }
        }
    }

    #[test]
    fn pending_tile_projection_survives_reentry_before_its_camera_updates() {
        let mut app = app();
        app.ui.perspective = false;
        app.ui.auto_ortho_faces = false;
        let ground = app.docs.views.active().id;
        for kind in [ViewKind::Model, ViewKind::Render] {
            let id = app.docs.views.open(kind, None, false);
            app.docs.views.set_spec(id, solidcraft_viewport::ViewSpec::new(Camera::default()));
            app.docs.views.activate(ground);
            let mut look = ViewLook::from_ui(&app.ui);
            look.options.auto_ortho_faces = false;
            look.options.perspective = false;
            app.docs.navigation.insert(id, look);
            with_view_look(&mut app, id, |app| app.ui.perspective = true);
            assert_eq!(app.docs.views.get(id).unwrap().spec.unwrap().camera.fov, 0.0);
            with_view_look(&mut app, id, |app| assert!(app.perspective_view()));
            assert!(!app.ui.perspective, "the ground keeps its own projection");
        }
    }

    /// #3187: dragging a tab along the strip drops it where it is released; a drag mostly down
    /// the window (it moves the window) or one Escape cancelled leaves the order as it was.
    #[test]
    fn dragging_a_tab_along_the_strip_moves_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.custom_titlebar = true;
        h.call("ui.resize", json!({"width": 1400, "height": 720}));
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        switch(&mut h.app, 0);
        h.frames(3);
        let at = |h: &mut crate::scenario::Harness, i: usize| {
            let [x, y] = h.at(&json!({"handle": format!("tab:design:{i}")})).unwrap();
            egui::pos2(x as f32, y as f32)
        };
        let button =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let path = |a: egui::Pos2, b: egui::Pos2| (1..=8).map(move |k| egui::Event::PointerMoved(a + (b - a) * (k as f32 / 8.0)));
        let (t0, t2) = (at(&mut h, 0), at(&mut h, 2));
        // Down first: that moves the window, and coming back along the bar moves no tab.
        let down = t0 + vec2(0.0, 20.0);
        h.app.synthetic.extend([egui::Event::PointerMoved(t0), button(t0, true)]);
        h.app.synthetic.extend(path(t0, down).chain(path(down, t2)));
        h.app.synthetic.push(button(t2, false));
        h.frames(24);
        assert_eq!(h.app.docs.active, 0, "a drag down the window leaves the tabs");
        assert_eq!(h.app.session.doc.features.len(), 1);
        h.app.synthetic.extend([egui::Event::PointerMoved(t0), button(t0, true)]);
        h.app.synthetic.extend(path(t0, t2));
        h.app.synthetic.push(button(t2, false));
        h.frames(16);
        assert_eq!(h.app.docs.active, 2, "the dragged tab is now last");
        assert_eq!(h.app.session.doc.features.len(), 1, "and still shows its design");
        let (t2, t1) = (at(&mut h, 2), at(&mut h, 1));
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        h.app.synthetic.extend([egui::Event::PointerMoved(t2), button(t2, true)]);
        h.app.synthetic.extend(path(t2, t1));
        h.app.synthetic.extend([escape, egui::Event::PointerMoved(t1), button(t1, false)]);
        h.frames(16);
        assert_eq!(h.app.docs.active, 2, "Escape put it back");
    }

    /// #5366: Ctrl+W closes the design shown: a saved one at once (the last one leaves the start
    /// page), an unsaved one after "save changes?", and on the start page it does nothing (the
    /// browser closes its tab there).
    #[test]
    fn ctrl_w_closes_the_design_shown() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        new_design(&mut h.app);
        h.app.run("solid.sphere", json!({"diameter": 8})).unwrap();
        h.app.session.mark_saved();
        assert_eq!(h.app.docs.count(), 2);
        h.frames(2);
        h.step(&json!({"key": "W", "cmd": true})).unwrap();
        h.frames(2);
        assert_eq!((h.app.docs.count(), h.app.docs.closing), (1, None), "the saved design closed without asking");
        assert!(!h.app.home.open, "the other design is shown");

        h.step(&json!({"key": "W", "cmd": true})).unwrap();
        h.frames(2);
        assert_eq!((h.app.docs.count(), h.app.docs.closing), (1, Some(0)), "the unsaved one asks first");
        answer_prompt(&mut h.app, Answer::DontSave);
        assert!(active_is_blank(&h.app) && h.app.home.open, "the last one closed: the start page");

        let revision = h.app.session.revision;
        h.step(&json!({"key": "W", "cmd": true})).unwrap();
        h.frames(2);
        assert_eq!((h.app.docs.closing, h.app.session.revision), (None, revision), "the start page has nothing to close");
        assert!(h.app.home.open);
    }

    /// #31816: Ctrl+W on a drawing sheet closes the view shown, as on the model: the key used to
    /// go to the sheet's own shortcuts and do nothing.
    #[test]
    fn ctrl_w_closes_the_sheet_shown() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.session.mark_saved();
        h.frames(2);
        let kinds = |h: &crate::scenario::Harness| views_info(&h.app, 0).iter().map(|(v, _)| format!("{:?}", v.kind)).collect::<Vec<_>>();
        assert_eq!(kinds(&h), ["Model", "Sheet"], "the drawing opened as its sheet's view");
        assert!(crate::drawing_workspace::active(&h.app), "the sheet is shown");
        h.step(&json!({"key": "W", "cmd": true})).unwrap();
        h.frames(2);
        assert_eq!(kinds(&h), ["Model"], "the sheet's view closed");
        assert_eq!((h.app.docs.count(), h.app.docs.closing), (1, None), "the design stays open");
    }

    #[test]
    fn tabs_keep_their_own_design() {
        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        a.session.selection = vec![solidcraft_engine::Sel::Body { name: "Body1".into() }];
        a.cam.distance = 123.0;
        new_design(&mut a);
        assert_eq!(a.docs.count(), 2);
        assert_eq!(a.docs.active, 1);
        assert!(a.session.doc.features.is_empty() && a.session.selection.is_empty());
        a.run("solid.sphere", json!({"diameter": 8})).unwrap();
        a.run("solid.sphere", json!({"diameter": 4})).unwrap();
        switch(&mut a, 0);
        assert_eq!(a.session.doc.features.len(), 1);
        assert_eq!(a.session.selection.len(), 1);
        assert!((a.cam.distance - 123.0).abs() < 1e-9);
        a.run("edit.undo", json!({})).unwrap();
        assert!(a.session.doc.features.is_empty(), "undo is this design's");
        switch(&mut a, 1);
        assert_eq!(a.session.doc.features.len(), 2, "the other design kept its features");
        // Unsaved: closing asks, Don't Save closes.
        close(&mut a, 1, false);
        assert_eq!(a.docs.closing, Some(1));
        assert_eq!(a.docs.count(), 2);
        close(&mut a, 1, true);
        assert_eq!(a.docs.count(), 1);
        assert_eq!(a.docs.active, 0);
        close(&mut a, 0, true);
        assert!(active_is_blank(&a) && a.home.open);
    }

    /// Direct tab creation remains available, including reuse of an untouched launch design.
    #[test]
    fn direct_new_tab_reuses_the_launch_design_then_opens_a_tab_every_time() {
        let mut a = app();
        a.home.open = true;
        new_tab(&mut a);
        assert_eq!(a.docs.count(), 1, "the launch's blank design is used");
        assert!(!a.home.open);
        new_tab(&mut a);
        new_tab(&mut a);
        assert_eq!(a.docs.count(), 3);
        assert_eq!(a.docs.active, 2);
    }

    /// The volume of the shown design's bodies, in mm³.
    fn shown_volume(a: &mut SolveApp) -> f64 {
        a.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
    }

    /// Three sheets in three tabs: a cube of side 10, 20 and 30 mm, each named, as a nesting
    /// program makes them. Tab order and ids come back with the app.
    fn three_sheets() -> (SolveApp, Vec<String>) {
        let mut a = app();
        let mut ids = Vec::new();
        for (n, side) in [(1, 10), (2, 20), (3, 30)] {
            if n == 1 {
                a.run("file.new", json!({"name": "Sheet 1"})).unwrap();
            } else {
                let reply = a.run("file.new", json!({"name": format!("Sheet {n}"), "new_tab": true})).unwrap();
                assert_eq!(reply["document_id"], json!(a.session.document_id), "the reply names the new design");
            }
            a.run("solid.box", json!({"length": side, "width": side, "height": side})).unwrap();
            ids.push(a.session.document_id.clone());
        }
        (a, ids)
    }

    /// `file.new` with `new_tab` opens a design in a tab of its own, after the active one, and
    /// shows it: three calls make three tabs with three ids, and the first two keep their contents.
    #[test]
    fn file_new_with_new_tab_opens_a_tab_each_time_and_keeps_the_others() {
        let (mut a, ids) = three_sheets();
        assert_eq!(a.docs.count(), 3);
        assert_eq!(a.docs.active, 2, "the new design is the one shown");
        let distinct: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(distinct.len(), 3, "{ids:?}");
        for (i, side) in [10.0, 20.0, 30.0].into_iter().enumerate() {
            switch(&mut a, i);
            assert_eq!(a.session.document_id, ids[i]);
            assert_eq!(a.session.doc.name, format!("Sheet {}", i + 1));
            assert!((shown_volume(&mut a) - side * side * side).abs() < 1e-6, "tab {i}");
        }
        assert_eq!(a.docs.count(), 3, "looking at the tabs opens none");
    }

    /// The new tab is always opened, even where the active design is blank (a launch's untouched
    /// design stays beside it), and without `new_tab` or with it false `file.new` replaces the
    /// active design as it always did.
    #[test]
    fn file_new_replaces_the_design_unless_it_is_asked_for_a_tab() {
        let mut a = app();
        a.run("file.new", json!({"new_tab": true})).unwrap();
        assert_eq!(a.docs.count(), 2, "the blank design is kept");
        for params in [json!({}), json!({"name": "Plain"}), json!({"new_tab": false}), json!({"new_tab": null, "name": "Plain"})] {
            let reply = a.run("file.new", params.clone()).unwrap();
            assert_eq!(a.docs.count(), 2, "{params}");
            assert_eq!(reply["document_id"], json!(a.session.document_id), "{params}: {reply}");
        }
    }

    /// `document.list` says which design is active, in tab order; `document.activate` shows one by
    /// its id, and the commands after it act on that design.
    #[test]
    fn document_list_and_activate_follow_the_tabs() {
        let (mut a, ids) = three_sheets();
        let listed = a.run("document.list", json!({})).unwrap();
        assert_eq!(listed["active_document_id"], json!(ids[2]), "{listed}");
        let rows = listed["documents"].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["document_id"].clone()).collect::<Vec<_>>(), ids.iter().map(|i| json!(i)).collect::<Vec<_>>());
        assert_eq!(rows.iter().map(|r| r["name"].clone()).collect::<Vec<_>>(), [json!("Sheet 1"), json!("Sheet 2"), json!("Sheet 3")]);
        assert_eq!(rows.iter().map(|r| r["active"].clone()).collect::<Vec<_>>(), [json!(false), json!(false), json!(true)]);
        assert!(rows.iter().all(|r| r["path"].is_null() && r["dirty"] == json!(true)), "{listed}");

        let shown = a.run("document.activate", json!({"document_id": ids[0]})).unwrap();
        assert_eq!((shown["document_id"].clone(), shown["name"].clone()), (json!(ids[0]), json!("Sheet 1")), "{shown}");
        assert_eq!((a.docs.active, &a.session.document_id), (0, &ids[0]));
        assert_eq!(a.run("document.list", json!({})).unwrap()["active_document_id"], json!(ids[0]));
        // A command acts on the shown design, and only on it.
        a.run("solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [50, 0, 0]})).unwrap();
        assert!((shown_volume(&mut a) - 1001.0).abs() < 1e-6);
        switch(&mut a, 1);
        assert!((shown_volume(&mut a) - 8000.0).abs() < 1e-6, "the other tab is as it was");

        // A name that no open design has changes nothing, and neither does the design already shown.
        for bad in [json!({"document_id": "no-such-design"}), json!({}), json!({"document_id": ids[0], "index": 1})] {
            assert!(a.run("document.activate", bad.clone()).is_err(), "{bad}");
            assert_eq!(a.docs.active, 1, "{bad}");
        }
        a.run("document.activate", json!({"document_id": ids[1]})).unwrap();
        assert_eq!(a.docs.active, 1);
    }

    /// #24254: while the File / Start page covers the designs, `document.list` says so, and
    /// `document.activate` on the active design brings it into view without changing tabs.
    #[test]
    fn document_list_says_the_start_page_covers_the_designs_and_activate_closes_it() {
        let (mut a, ids) = three_sheets();
        assert_eq!(a.run("document.list", json!({})).unwrap()["start_page"], false);
        let revision = a.session.revision;
        a.home.show(revision);
        assert!(a.home.open);
        let listed = a.run("document.list", json!({})).unwrap();
        assert_eq!(listed["start_page"], true, "{listed}");
        a.run("document.activate", json!({"document_id": ids[2]})).unwrap();
        assert!(!a.home.open, "showing the design closes the Start page");
        assert_eq!(a.docs.active, 2, "the active design stays active");
        assert_eq!(a.run("document.list", json!({})).unwrap()["start_page"], false);
    }

    /// A caller kept to some folders sees no path for a design saved outside them and cannot show
    /// it; a design inside them, or one never saved, is listed and shown as before.
    #[test]
    fn a_scoped_caller_neither_sees_nor_shows_a_design_from_outside_its_folders() {
        use solidcraft_engine::io::vfs::{self, PathScope};
        let base = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-doc-list-scope-{}", std::process::id()));
        let (inside, outside) = (base.join("inside"), base.join("outside"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let (mine, theirs) = (inside.join("a.solidcraft"), outside.join("b.solidcraft"));
        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();

        let (mut a, ids) = three_sheets();
        for (i, p) in [(0, &mine), (1, &theirs)] {
            switch(&mut a, i);
            a.session.path = Some(text(p));
        }
        switch(&mut a, 2);

        let scope = || Some(PathScope::new([inside.clone()]));
        let listed = vfs::scoped(scope(), || a.run("document.list", json!({}))).unwrap();
        let rows = listed["documents"].as_array().unwrap();
        assert_eq!(rows[0]["path"], json!(text(&mine)), "{listed}");
        assert!(rows[1]["path"].is_null(), "an outside path is not told: {listed}");
        assert!(rows[2]["path"].is_null(), "{listed}");
        assert_eq!(rows[1]["document_id"], json!(ids[1]), "the design itself is still listed");
        assert_eq!(rows[1]["name"], json!("b"), "a saved design is named by its file");

        let refused = vfs::scoped(scope(), || a.run("document.activate", json!({"document_id": ids[1]}))).unwrap_err();
        assert!(refused.contains("outside the folders this caller may use"), "{refused}");
        assert!(!refused.contains(&text(&theirs)) && !refused.contains("b.solidcraft"), "the refusal names the hidden path: {refused}");
        assert_eq!(a.docs.active, 2, "a refused design is not shown");
        vfs::scoped(scope(), || a.run("document.activate", json!({"document_id": ids[0]}))).unwrap();
        assert_eq!(a.docs.active, 0);
        // The unsaved design has no file to refuse, and an unscoped caller is not limited.
        vfs::scoped(scope(), || a.run("document.activate", json!({"document_id": ids[2]}))).unwrap();
        a.run("document.activate", json!({"document_id": ids[1]})).unwrap();
        assert_eq!(a.docs.active, 1);
        let _ = std::fs::remove_dir_all(base);
    }

    /// While the assistant follows its own conversation's design, another tab is not shown unless
    /// shared session across tabs is enabled (Part of #23624).
    #[test]
    fn document_activate_keeps_to_the_design_the_assistant_follows() {
        let (mut a, ids) = three_sheets();
        a.agent_chat.following_document = true;
        assert!(a.run("document.activate", json!({"document_id": ids[0]})).is_err());
        assert_eq!(a.docs.active, 2);
        assert!(a.run("document.activate", json!({"document_id": ids[2]})).is_ok(), "the design shown stays shown");
        a.preferences.agent_shared_session = true;
        a.run("document.activate", json!({"document_id": ids[0]})).unwrap();
        assert_eq!(a.docs.active, 0, "shared session allows switching tabs during an assistant turn");
        a.preferences.agent_shared_session = false;
        a.agent_chat.following_document = false;
        a.run("document.activate", json!({"document_id": ids[1]})).unwrap();
        assert_eq!(a.docs.active, 1);
    }

    /// `doc.open` with `new_tab` opens the file in a tab of its own, keeps the design that was
    /// open, and a failed open leaves the tabs and the shown design as they were.
    #[test]
    fn doc_open_with_new_tab_keeps_the_open_design() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-doc-open-tab-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sheet.solidcraft").to_string_lossy().into_owned();
        let mut saved = solidcraft_engine_app::session();
        saved.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        saved.execute("file.save_as", &json!({"path": file})).unwrap();

        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let first = a.session.document_id.clone();
        let loaded = a.run("doc.open", json!({"path": file, "new_tab": true})).unwrap();
        for key in ["already_open", "reloaded", "dirty"] {
            assert!(loaded.get(key).is_none(), "{loaded}");
        }
        assert_eq!((a.docs.count(), a.docs.active), (2, 1));
        assert_eq!(a.session.path.as_deref(), Some(file.as_str()));
        assert!((shown_volume(&mut a) - 125.0).abs() < 1e-6);
        switch(&mut a, 0);
        assert_eq!(a.session.document_id, first);
        assert!((shown_volume(&mut a) - 1000.0).abs() < 1e-6, "the design that was open is as it was");

        // The file is open in the second tab already: it is shown, not opened a second time.
        let shown = a.run("doc.open", json!({"path": file, "new_tab": true})).unwrap();
        assert_eq!((a.docs.count(), a.docs.active), (2, 1), "{shown}");
        assert_eq!(shown["path"], json!(file));
        assert_eq!(shown["already_open"], true, "{shown}");
        assert_eq!(shown["reloaded"], false, "{shown}");
        assert_eq!(shown["dirty"], false, "{shown}");

        // Opening again after an unsaved change reports the two features in memory (#18781).
        a.run("solid.box", json!({"length": 2, "width": 3, "height": 4, "corner": [10, 0, 0]})).unwrap();
        let edited = a.session.doc.clone();
        switch(&mut a, 0);
        let reused = a.run("doc.open", json!({"path": file, "new_tab": true})).unwrap();
        assert_eq!(reused["already_open"], true, "{reused}");
        assert_eq!(reused["reloaded"], false, "{reused}");
        assert_eq!(reused["dirty"], true, "{reused}");
        assert_eq!(reused["features"], 2, "{reused}");
        assert!(std::sync::Arc::ptr_eq(&edited, &a.session.doc));
        switch(&mut a, 0);

        let missing = dir.join("missing.solidcraft").to_string_lossy().into_owned();
        assert!(a.run("doc.open", json!({"path": missing, "new_tab": true})).is_err());
        assert_eq!((a.docs.count(), a.docs.active), (2, 0), "no stray tab");
        assert_eq!(a.session.document_id, first);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `new_tab` is taken off the parameters only when it is a boolean or null: any other value
    /// stays, for the engine's contract check to see. `document.list` is told from the commands
    /// that change the design, in any spelling, so it is not held while a file loads.
    #[test]
    fn new_tab_values_and_the_list_request_are_read_exactly() {
        solidcraft_engine_app::install();
        for (given, taken, kept) in [
            (json!({"new_tab": true}), true, false),
            (json!({"new_tab": false}), false, false),
            (json!({"new_tab": null}), false, false),
            (json!({"new_tab": "yes"}), false, true),
            (json!({"new_tab": 1}), false, true),
            (json!({}), false, false),
        ] {
            let mut params = given.clone();
            assert_eq!(take_new_tab(&mut params), taken, "{given}");
            assert_eq!(params.get("new_tab").is_some(), kept, "{given}");
        }
        let request = |method: &str, params: Value| crate::ControlRequest::new(method, params).0;
        assert!(crate::control_job::lists_designs(&request("engine.execute", json!({"command": "document.list"}))));
        assert!(crate::control_job::lists_designs(&request("command", json!({"id": "DOCUMENT.LIST", "params": null}))));
        assert!(!crate::control_job::lists_designs(&request("engine.execute", json!({"command": "document.activate"}))));
        assert!(!crate::control_job::lists_designs(&request("engine.execute", json!({"command": "file.new"}))));
        assert!(!crate::control_job::lists_designs(&request("document.inspect", json!({}))));
    }

    /// The tabs are the window's: a batch or a script that opens or shows one would roll back, or
    /// go on, in the wrong design, so they are refused as the other tab switches are.
    #[test]
    fn a_batch_may_not_open_or_show_a_design() {
        let (a, ids) = three_sheets();
        for step in [
            json!({"command": "file.new", "params": {"new_tab": true}}),
            json!({"command": "document.activate", "params": {"document_id": ids[0]}}),
            json!({"command": "document.close", "params": {"document_id": ids[2]}}),
        ] {
            assert!(crate::control::batch_refusal(std::slice::from_ref(&step)).is_some(), "{step}");
        }
        for step in [json!({"command": "file.new", "params": {"new_tab": false}}), json!({"command": "document.list"})] {
            assert!(crate::control::batch_refusal(std::slice::from_ref(&step)).is_none(), "{step}");
        }
        assert_eq!(a.docs.count(), 3);
    }

    /// Quitting asks once per design with unsaved changes: Don't Save moves on (and keeps no
    /// recovery copy), Save saves and moves on, and the app quits after the last answer.
    #[test]
    fn quit_asks_about_each_unsaved_design_then_quits() {
        let mut a = app();
        request_quit(&mut a);
        assert!(a.quit_requested, "nothing unsaved: quits at once");

        let mut a = app();
        a.preferences.save_prompt_one_at_a_time = true;
        let file = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-quit-save-{}.solidcraft", std::process::id()));
        let _ = std::fs::remove_file(&file);
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        a.run("file.save_as", json!({"path": file.to_string_lossy()})).unwrap();
        a.run("solid.sphere", json!({"diameter": 4})).unwrap();
        new_design(&mut a);
        a.run("solid.sphere", json!({"diameter": 8})).unwrap();
        assert!(dirty(&a, 0) && dirty(&a, 1));

        request_quit(&mut a);
        assert!(!a.quit_requested);
        assert_eq!(a.docs.closing, Some(0), "the first unsaved design is asked about first");
        assert_eq!(a.docs.active, 0, "and shown");
        answer_prompt(&mut a, Answer::Save);
        crate::save_job::tick(&mut a, true);
        assert!(!dirty(&a, 0), "saved");
        assert_eq!(
            std::fs::read(&file).ok().and_then(|b| solidcraft_engine::io::read_design(&b).ok()).map(|d| d.features.len()),
            Some(2),
            "the file holds the change"
        );
        assert_eq!(a.docs.closing, Some(1), "then the next one");
        assert!(!a.quit_requested);
        answer_prompt(&mut a, Answer::DontSave);
        assert_eq!(a.docs.closing, None);
        assert!(a.quit_requested, "every design answered: quit");
        assert!(!any_dirty(&a), "Don't Save discards: nothing is kept for recovery");
        // The next launch reopens the saved design; the never-saved one has no file (#5542).
        let path = file.to_string_lossy().to_string();
        assert_eq!(a.preferences.open_designs, vec![path.clone()]);
        assert_eq!(designs_to_reopen(&a), vec![path]);
        a.preferences.reopen_designs = false;
        assert!(designs_to_reopen(&a).is_empty(), "turned off in Preferences");
        a.preferences.reopen_designs = true;
        let _ = std::fs::remove_file(&file);
        assert!(designs_to_reopen(&a).is_empty(), "a file that is gone is skipped");
    }

    /// #5064: a design that kills the app while it is being reopened is skipped once, with the
    /// reason said, and the launch after that reopens normally again.
    #[test]
    fn reopen_plan_skips_what_killed_the_last_session() {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-reopen-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("part.solidcraft");
        std::fs::write(&file, []).unwrap();
        let path = file.to_string_lossy().to_string();
        let mut a = app();
        a.preferences.open_designs = vec![path.clone()];

        // A normal launch: it reopens the design and marks that it is doing so.
        assert_eq!(reopen_plan(&a, Some(&dir)), (vec![path.clone()], Vec::new()));
        // The session dies while opening it: the marker survives, so the next launch skips it
        // and says what it skipped.
        assert_eq!(
            reopen_plan(&a, Some(&dir)),
            (Vec::new(), vec![path.clone()]),
            "the design that killed the last session is skipped, with the reason"
        );
        // The skip cleared the marker: the launch after it works normally again.
        assert_eq!(reopen_plan(&a, Some(&dir)), (vec![path.clone()], Vec::new()));
        // No recovery folder on this system: the guard is off, the plain list is used.
        assert_eq!(reopen_plan(&a, None).0, vec![path]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Cancel, Esc's answer, or a Save that saves nothing (a never-saved design whose Save As
    /// picker is cancelled) stay open with the changes.
    #[test]
    fn quit_cancelled_or_unsaved_stays_open() {
        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        request_quit(&mut a);
        assert_eq!(a.docs.closing, Some(0));
        answer_prompt(&mut a, Answer::Cancel);
        assert!(!a.quit_requested && a.docs.closing.is_none() && a.docs.quitting.is_none());
        assert!(a.session.is_dirty(), "the changes are still there");

        // No Save As picker answer (the default services have none): not saved, so no quit.
        request_quit(&mut a);
        answer_prompt(&mut a, Answer::Save);
        assert!(!a.quit_requested && a.docs.quitting.is_none() && a.session.is_dirty());

        // A picked file: saved, then quit.
        let file = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-quit-saveas-{}.solidcraft", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let to = file.to_string_lossy().to_string();
        a.services.pick_save = Some(Box::new(move |_: &str, _: &[&str]| Box::pin(std::future::ready(Some(to.clone())))));
        request_quit(&mut a);
        answer_prompt(&mut a, Answer::Save);
        assert!(!a.quit_requested && a.file_picker_busy());
        crate::file_picker::tick(&mut a, &crate::fonts::test_context());
        crate::save_job::tick(&mut a, true);
        assert!(a.quit_requested && file.exists());
        let _ = std::fs::remove_file(&file);
    }

    /// #680: "Project face edges into new sketches" is a preference: it holds in new tabs, in
    /// the tab switched to, in a design adopted over a blank one and after the last tab closes,
    /// and it is what the preferences file keeps.
    #[test]
    fn auto_project_follows_the_user_across_tabs() {
        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        a.run("sketch.auto_project", json!({"value": false})).unwrap();
        new_design(&mut a);
        assert_eq!(a.docs.count(), 2);
        assert!(!a.session.auto_project, "a new tab");
        a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        a.run("sketch.auto_project", json!({"value": true})).unwrap();
        switch(&mut a, 0);
        assert!(a.session.auto_project, "the tab switched to");
        a.run("sketch.auto_project", json!({"value": false})).unwrap();
        switch(&mut a, 1);
        assert!(!a.session.auto_project);
        let prefs: Value = serde_json::from_str(&a.prefs()).unwrap();
        assert_eq!(prefs["auto_project"], false);
        close(&mut a, 1, true);
        close(&mut a, 0, true);
        assert!(active_is_blank(&a) && !a.session.auto_project, "after the last tab closes");
        adopt(&mut a, solidcraft_engine_app::session());
        assert_eq!(a.docs.count(), 1);
        assert!(!a.session.auto_project, "a design adopted over a blank one");
    }

    /// Projecting references as construction geometry is the user's too (#13142), like
    /// auto-projection: it holds in new tabs, the tab switched to, after the last tab closes and
    /// in a design adopted over a blank one, and the preferences file keeps it.
    #[test]
    fn project_construction_follows_the_user_across_tabs() {
        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        a.session.project_construction = true;
        new_design(&mut a);
        assert!(a.session.project_construction, "a new tab");
        a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        switch(&mut a, 0);
        assert!(a.session.project_construction, "the tab switched to");
        let prefs: Value = serde_json::from_str(&a.prefs()).unwrap();
        assert_eq!(prefs["project_construction"], true);
        close(&mut a, 1, true);
        close(&mut a, 0, true);
        assert!(active_is_blank(&a) && a.session.project_construction, "after the last tab closes");
        adopt(&mut a, solidcraft_engine_app::session());
        assert!(a.session.project_construction, "a design adopted over a blank one");
    }

    /// The host's pre-command check holds in every tab: new ones, the one switched to, a design
    /// adopted over a blank one and after the last tab closes.
    #[test]
    fn the_command_check_follows_the_host_across_tabs() {
        let mut a = app();
        a.session.set_command_check(Some(std::sync::Arc::new(
            |id: &str, _: &Value, _: &Session| {
                if id == "solid.box" { Err("no boxes".to_string()) } else { Ok(()) }
            },
        )));
        assert_eq!(a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})), Err("no boxes".to_string()));
        a.run("solid.cylinder", json!({"radius": 5, "height": 10})).unwrap();
        new_design(&mut a);
        assert_eq!(a.docs.count(), 2);
        assert!(a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).is_err(), "a new tab");
        switch(&mut a, 0);
        assert!(a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).is_err(), "the tab switched to");
        close(&mut a, 1, true);
        close(&mut a, 0, true);
        assert!(a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).is_err(), "after the last tab closes");
        adopt(&mut a, solidcraft_engine_app::session());
        assert!(a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).is_err(), "a design adopted over a blank one");
    }

    /// The Origin visibility preference on Hidden hides the Origin of designs that don't keep its eye; a design that
    /// does keeps it, along with the rest of the browser's view, in its tab and in its file.
    #[test]
    fn the_browsers_view_follows_each_design_and_the_origin_preference() {
        let mut a = app();
        assert!(a.origin_shown());
        a.preferences.hide_origin = crate::prefs::OriginDisplay::Hidden;
        assert!(!a.origin_shown() && !a.session.is_dirty(), "the preference is not a change to the design");
        let mut b = app();
        b.load_prefs(&a.prefs());
        assert!(b.preferences.hide_origin == crate::prefs::OriginDisplay::Hidden && !b.origin_shown(), "the preference is kept between runs");
        // This design shows its Origin and locks its body and hides its Sketches folder.
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        a.set_origin_shown(true);
        a.session.visibility.locked_bodies.push("Body1".into());
        a.session.visibility.hidden_folders.push("c0/sketches".into());
        new_design(&mut a);
        assert!(!a.origin_shown() && a.session.visibility.is_empty(), "a new design follows the preference");
        switch(&mut a, 0);
        assert!(a.origin_shown() && a.session.visibility.locked_bodies == ["Body1"] && a.session.folder_hidden("c0/sketches"));
        // Opened again, the design's own Origin setting wins over the preference.
        let text = a.session.design().to_json();
        let mut c = app();
        c.preferences.hide_origin = crate::prefs::OriginDisplay::Hidden;
        c.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&text).unwrap());
        assert!(c.origin_shown() && c.session.visibility == a.session.visibility);
    }

    /// The Origin visibility preference on Automatic hides the Origin as the first sketch starts, once its plane is
    /// picked, not when it is finished. Cancelling that sketch shows it again; the other settings are not touched.
    #[test]
    fn an_automatic_origin_hides_as_the_first_sketch_starts() {
        let mut a = app();
        a.preferences.hide_origin = crate::prefs::OriginDisplay::Automatic;
        a.start("sketch.create");
        assert!(a.origin_shown() && a.origin_visible(), "choosing the plane still shows it");
        assert_eq!(crate::viewport::origin_planes(&a).len(), 3);
        a.dialog = None;
        a.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert!(!a.origin_shown(), "the first sketch hides it as it starts");
        a.run("sketch.cancel", json!({})).unwrap();
        assert!(a.origin_shown(), "cancelling it leaves the Origin as it was");
        a.run("sketch.create", json!({"plane": "XY"})).unwrap();
        a.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
        assert!(!a.origin_shown());
        a.run("sketch.finish", json!({})).unwrap();
        assert!(!a.origin_shown(), "finishing it keeps it hidden");
        a.run("timeline.roll_to", json!({"position": 0})).unwrap();
        assert!(a.origin_shown(), "rolled back before the sketch");
        a.run("timeline.roll_to", json!({})).unwrap();
        assert!(!a.origin_shown());
        a.run("sketch.create", json!({"plane": "XZ"})).unwrap();
        a.run("sketch.cancel", json!({})).unwrap();
        assert!(!a.origin_shown(), "cancelling a later sketch changes nothing");
        a.set_origin_shown(true);
        a.run("sketch.create", json!({"plane": "XZ"})).unwrap();
        assert!(a.origin_shown(), "the Browser's eye wins");
        let mut shown = app();
        shown.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
        shown.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert!(shown.origin_shown(), "Shown keeps it");
        let mut hidden = app();
        hidden.preferences.hide_origin = crate::prefs::OriginDisplay::Hidden;
        hidden.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert!(!hidden.origin_shown(), "Hidden keeps it hidden");
    }

    /// The Origin visibility preference on Automatic: the Origin shows until the design has a body (or a sketch), and
    /// again when the body is undone or rolled back. It saves nothing in the design, the Browser's
    /// eye wins over it, and each design decides by its own bodies.
    #[test]
    fn an_automatic_origin_hides_once_the_design_has_a_body() {
        let mut a = app();
        a.preferences.hide_origin = crate::prefs::OriginDisplay::Automatic;
        assert!(a.origin_shown(), "an empty design shows it");
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(!a.origin_shown(), "the first body hides it");
        assert!(crate::viewport::origin_planes(&a).is_empty() && crate::viewport::origin_axes(&a).is_empty());
        assert!(a.session.visibility.is_empty(), "nothing is saved in the design");
        a.start("sketch.create");
        assert_eq!(crate::viewport::origin_planes(&a).len(), 3, "Create Sketch still offers the planes");
        a.dialog = None;
        a.session.visibility.hidden_bodies.push("Body1".into());
        assert!(!a.origin_shown(), "hiding the body does not bring it back");
        a.session.visibility.hidden_bodies.clear();
        let body = a.session.doc.features.last().unwrap().id;
        a.edit_feature(body);
        assert!(a.dialog.is_some() && a.session.model.state().bodies.is_empty(), "the edit rolls back before the body");
        assert!(!a.origin_shown(), "editing the first body leaves it hidden");
        crate::dialogs::cancel(&mut a);
        assert!(!a.origin_shown());
        a.run("timeline.roll_to", json!({"position": 0})).unwrap();
        assert!(a.origin_shown(), "rolled back before the body");
        a.run("timeline.roll_to", json!({})).unwrap();
        assert!(!a.origin_shown());
        let mut undone = 0;
        while !a.session.model.state().bodies.is_empty() && undone < 5 {
            a.run("edit.undo", json!({})).unwrap();
            undone += 1;
        }
        assert!(a.origin_shown(), "undoing the body shows it again");
        a.run("edit.redo", json!({})).unwrap();
        assert!(!a.origin_shown(), "redoing it hides it");
        new_design(&mut a);
        assert!(a.origin_shown(), "another design has no body yet");
        switch(&mut a, 0);
        assert!(!a.origin_shown());
        a.set_origin_shown(true);
        assert!(a.origin_shown(), "the Browser's eye wins");
        let text = a.session.design().to_json();
        a.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&text).unwrap());
        assert!(a.origin_shown(), "and the design keeps it");
    }

    /// #1205: Units of new designs apply to the empty design a launch shows, to New while that
    /// design is still empty, to `file.new`, and to the blank design left when the last tab closes.
    /// A design that already has features keeps its units.
    #[test]
    fn new_designs_use_the_preferred_units_including_a_blank_one() {
        let mut a = app();
        a.preferences.default_units = "in".into();
        assert_eq!(a.session.doc.units, "mm");
        // What a launch with no file does after reading preferences.
        crate::prefs::apply_new_design(&mut a);
        assert_eq!(a.session.doc.units, "in");
        assert!(!a.session.is_dirty());
        assert!(active_is_blank(&a));
        let tabs = a.docs.count();
        new_design(&mut a);
        assert_eq!(a.docs.count(), tabs, "New on an empty design does not open another tab");
        assert_eq!(a.session.doc.units, "in");
        assert!(!a.session.is_dirty());
        // Geometry already there is left alone. New then opens a tab in the preferred units.
        a.run("solid.box", json!({"length": 25.4, "width": 25.4, "height": 25.4})).unwrap();
        assert_eq!(a.session.doc.units, "in");
        a.preferences.default_units = "ft".into();
        new_design(&mut a);
        assert_eq!(a.docs.count(), tabs + 1);
        assert_eq!(a.session.doc.units, "ft");
        assert!(a.session.doc.features.is_empty());
        assert!(!a.session.is_dirty());
        a.run("file.new", json!({"name": "From command"})).unwrap();
        assert_eq!(a.session.doc.units, "ft");
        assert_eq!(a.session.doc.name, "From command");
        assert!(!a.session.is_dirty());
        // Closing every tab leaves a blank design in the preferred units.
        assert_eq!(a.docs.count(), 2);
        let active = a.docs.active;
        close(&mut a, active, true);
        assert_eq!(a.docs.count(), 1);
        assert!(!a.session.doc.features.is_empty(), "the other tab still has its part");
        close(&mut a, 0, true);
        assert!(active_is_blank(&a));
        assert_eq!(a.session.doc.units, "ft");
        assert!(!a.session.is_dirty());
    }

    /// A design built elsewhere replaces a blank one and gets a tab otherwise.
    #[test]
    fn adopt_reuses_a_blank_design() {
        let mut a = app();
        let mut s = solidcraft_engine_app::session();
        s.run_script(&solidcraft_engine::sample::script()).unwrap();
        adopt(&mut a, s);
        assert_eq!(a.docs.count(), 1);
        assert!(!a.session.doc.features.is_empty());
        adopt(&mut a, solidcraft_engine_app::session());
        assert_eq!(a.docs.count(), 2);
        let v = control(&mut a, &json!({"action": "switch", "index": 0}));
        assert_eq!(v["active"], 0);
        assert_eq!(v["documents"].as_array().map(Vec::len), Some(2));
    }

    /// The items picked in the open dialog's first input.
    fn dialog_picks(a: &SolveApp) -> Vec<solidcraft_engine::Sel> {
        a.dialog.as_ref().and_then(|d| d.inputs.first()).map(|i| i.items.clone()).unwrap_or_default()
    }

    /// Tab 1: a box measured between two corners, on INSPECT. Tab 2: a sketch with the Line tool.
    fn measuring_and_drawing(keep: bool, remember: bool) -> (SolveApp, Vec<solidcraft_engine::Sel>) {
        let mut a = app();
        a.preferences.keep_work_on_tab_switch = keep;
        a.preferences.remember_toolbar_tab = remember;
        a.run("solid.box", json!({"length": 3, "width": 4, "height": 12, "body_name": "Box"})).unwrap();
        a.session.selection =
            [[0.0, 0.0, 0.0], [3.0, 4.0, 12.0]].into_iter().map(|p| solidcraft_engine::Sel::Vertex { body: "Box".into(), point: p.into() }).collect();
        a.ui.tab = "INSPECT".into();
        a.start("inspect.measure");
        let picks = dialog_picks(&a);
        assert_eq!(picks.len(), 2, "Measure opens on the two picked corners");
        new_design(&mut a);
        a.run("sketch.create", json!({"plane": "XY"})).unwrap();
        crate::workspace::sync_context(&mut a);
        a.start("sketch.line");
        assert!(a.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line") && a.ui.tab == "SKETCH");
        (a, picks)
    }

    /// #9360: with "Keep dialogs and tools open when switching designs", each design tab has its
    /// open dialog (with its picks), its tool and its toolbar tab back when it is shown again, and
    /// none of them shows in the other design.
    #[test]
    fn tabs_keep_their_dialog_tool_and_toolbar_tab_with_the_preference() {
        // Without remember_toolbar_tab, so the toolbar tab comes from this preference alone.
        let (mut a, picks) = measuring_and_drawing(true, false);
        switch(&mut a, 0);
        assert!(a.tool.is_none(), "the Line tool stays with the sketch's design");
        assert!(matches!(a.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Measure { .. })), "Measure is open again");
        assert_eq!(dialog_picks(&a), picks, "with the same two corners");
        assert_eq!(a.ui.tab, "INSPECT");
        assert!(a.session.active_sketch.is_none());
        switch(&mut a, 1);
        assert!(a.dialog.is_none(), "Measure stays with the box's design");
        assert!(a.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line"), "the Line tool is back");
        assert!(a.session.active_sketch.is_some());
        assert_eq!(a.ui.tab, "SKETCH");
        // Kept work comes back even once the preference is off; after that, a switch cancels.
        a.preferences.keep_work_on_tab_switch = false;
        switch(&mut a, 0);
        assert!(dialog_picks(&a) == picks && a.ui.tab == "INSPECT");
        switch(&mut a, 1);
        switch(&mut a, 0);
        assert!(a.dialog.is_none() && a.ui.tab == "MODEL");
    }

    /// Parameters and Design Properties have places of their own beside the dialog. With "Keep
    /// dialogs and tools open when switching designs" they stay with their design, as Config
    /// Table does, with what was typed in them; without it a switch closes them.
    #[test]
    fn parameters_and_design_properties_stay_with_their_design_with_the_preference() {
        let mut a = app();
        a.preferences.keep_work_on_tab_switch = true;
        a.run("solid.box", json!({"length": 3, "width": 4, "height": 12})).unwrap();
        a.run("parameters.add", json!({"name": "width", "expression": "80 mm"})).unwrap();
        let saved = a.session.doc.param("width").map(|p| p.expr.clone());
        crate::params_dialog::open(&mut a);
        a.params.as_mut().unwrap().editing.insert("width".into(), "90 mm".into());
        crate::design_properties::open(&mut a);
        *a.design_properties.as_mut().unwrap().fields.first_mut().unwrap() = "Typed, not saved".into();
        new_design(&mut a);
        assert!(a.params.is_none() && a.design_properties.is_none(), "both windows stay with the first design");
        switch(&mut a, 0);
        let held = a.params.as_ref().and_then(|d| d.editing.get("width")).map(String::as_str);
        assert_eq!(held, Some("90 mm"), "Parameters is open again with its held edit");
        let typed = a.design_properties.as_ref().and_then(|d| d.fields.first()).map(String::as_str);
        assert_eq!(typed, Some("Typed, not saved"), "Design Properties is open again with what was typed");
        assert_eq!(a.session.doc.param("width").map(|p| p.expr.clone()), saved, "the held edit is not applied");
        switch(&mut a, 1);
        assert!(a.params.is_none() && a.design_properties.is_none());
        // Without the preference a switch closes them, as before.
        a.preferences.keep_work_on_tab_switch = false;
        switch(&mut a, 0);
        assert!(a.params.is_some() && a.design_properties.is_some(), "kept windows come back");
        switch(&mut a, 1);
        switch(&mut a, 0);
        assert!(a.params.is_none() && a.design_properties.is_none());
    }

    /// Without the preference (the default), a switch cancels the dialog and the tool, as before
    /// #9360; with `remember_toolbar_tab` on (off by default) the design keeps its toolbar tab.
    #[test]
    fn a_tab_switch_cancels_the_dialog_and_tool_by_default() {
        let defaults = crate::prefs::Prefs::default();
        assert!(!defaults.keep_work_on_tab_switch && !defaults.remember_toolbar_tab);
        let (mut a, _) = measuring_and_drawing(false, true);
        switch(&mut a, 0);
        assert!(a.dialog.is_none() && a.tool.is_none());
        assert_eq!(a.ui.tab, "INSPECT", "the box's design is back on the tab it was using");
        switch(&mut a, 1);
        assert!(a.dialog.is_none() && a.tool.is_none());
        // The sketch itself stays open in its design, so its tab is SKETCH.
        assert_eq!(a.ui.tab, "SKETCH");
    }

    /// With both preferences off, a switch shows MODEL, as before.
    #[test]
    fn without_remember_toolbar_tab_a_switch_shows_model() {
        let (mut a, _) = measuring_and_drawing(false, false);
        switch(&mut a, 0);
        assert!(a.dialog.is_none() && a.tool.is_none());
        assert_eq!(a.ui.tab, "MODEL");
        switch(&mut a, 1);
        assert_eq!(a.ui.tab, "SKETCH", "an open sketch still shows its own tab");
    }

    /// A new tab with a box in it, so [`new_design`] doesn't reuse it as a blank design.
    fn new_design_with_a_box(a: &mut SolveApp) {
        new_design(a);
        a.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
    }

    /// Each design comes back on the toolbar tab it was last using: one left on SURFACE is on
    /// SURFACE again after another design, left on MODEL, was shown; a new design starts on MODEL.
    #[test]
    fn each_design_remembers_its_own_toolbar_tab() {
        let mut a = app();
        a.preferences.remember_toolbar_tab = true;
        a.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        a.ui.tab = "SURFACE".into();
        new_design_with_a_box(&mut a);
        assert_eq!(a.docs.count(), 2);
        assert_eq!(a.ui.tab, "MODEL", "a new design starts on MODEL");
        new_design_with_a_box(&mut a);
        a.ui.tab = "INSPECT".into();
        for (i, tab) in [(0, "SURFACE"), (1, "MODEL"), (2, "INSPECT"), (0, "SURFACE"), (2, "INSPECT"), (1, "MODEL")] {
            switch(&mut a, i);
            assert_eq!(a.ui.tab, tab, "design {i}");
        }
        // A tab changed after a switch is the one remembered next time.
        a.ui.tab = "VIEW".into();
        switch(&mut a, 0);
        switch(&mut a, 1);
        assert_eq!(a.ui.tab, "VIEW");
    }

    /// A remembered tab hidden from the toolbar since falls back to MODEL, as a hidden tab does.
    #[test]
    fn a_remembered_tab_hidden_since_falls_back_to_model() {
        let mut a = app();
        a.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        a.ui.tab = "SURFACE".into();
        new_design_with_a_box(&mut a);
        assert_eq!(a.docs.count(), 2);
        a.preferences.hidden_toolbar_tabs = vec!["SURFACE".into()];
        switch(&mut a, 0);
        assert_eq!(a.ui.tab, "MODEL");
    }

    /// A design with a box and a drawing of two sheets, open: the sheets' ids.
    fn two_sheet_drawing(a: &mut SolveApp) -> [u64; 2] {
        a.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        a.run("drawing.create", json!({})).unwrap();
        a.run("drawing.sheet.add", json!({"name": "Inspection sheet"})).unwrap();
        let drawing = a.session.drawing("test").unwrap();
        [0, 1].map(|i| drawing.sheets[i].id)
    }

    /// K10 (#3890): each tab keeps its own Drawing workspace. The sheet and the zoom chosen in one
    /// tab come back with it, and the other tab's never show in it.
    #[test]
    fn a_drawing_tab_keeps_its_sheet_and_zoom() {
        use crate::drawing_sheet_page::{active_sheet, select_sheet, set_zoom, zoom_percent};
        let ctx = egui::Context::default();
        let mut a = app();
        let [_, second] = two_sheet_drawing(&mut a);
        select_sheet(&mut a, second);
        set_zoom(&mut a, &ctx, 1.5);
        new_design(&mut a);
        let [other, _] = two_sheet_drawing(&mut a);
        select_sheet(&mut a, other);
        set_zoom(&mut a, &ctx, 0.5);
        switch(&mut a, 0);
        assert_eq!(active_sheet(&a), Some(second), "the first tab is back on its second sheet");
        assert!((zoom_percent(&a, &ctx) - 150.0).abs() < 1.0, "at 150 %: {}", zoom_percent(&a, &ctx));
        switch(&mut a, 1);
        assert_eq!(active_sheet(&a), Some(other));
        assert!((zoom_percent(&a, &ctx) - 50.0).abs() < 1.0, "at 50 %: {}", zoom_percent(&a, &ctx));
    }

    /// #44004: a design left on its sheet comes back in its drawing: the ribbon's tab is one of the
    /// drawing's, also when no tab was kept for it. A design left in the model comes back there.
    #[test]
    fn a_design_left_on_its_sheet_comes_back_in_its_drawing() {
        for keep in [false, true] {
            let mut a = app();
            assert!(a.preferences.workspace_follows_view, "on by default");
            a.preferences.keep_work_on_tab_switch = keep;
            let [sheet, _] = two_sheet_drawing(&mut a);
            crate::drawing_sheet_page::select_sheet(&mut a, sheet);
            assert!(crate::drawing_workspace::active(&a), "on the sheet, keep = {keep}");
            a.ui.tab = "DRAWING ANNOTATE".into();
            new_design(&mut a);
            assert_eq!(a.ui.tab, "MODEL");
            switch(&mut a, 0);
            assert!(crate::workspace::sheet_scope(&a), "the sheet is back, keep = {keep}");
            let expected = if keep { "DRAWING ANNOTATE" } else { "DRAWING LAYOUT" };
            assert_eq!(a.ui.tab, expected, "the kept tab, or Layout, keep = {keep}");
            assert!(crate::workspace::visible_tabs(&a).contains(&a.ui.tab.as_str()));
            switch(&mut a, 1);
            assert_eq!(a.ui.tab, "MODEL", "the other design was in its model, keep = {keep}");
        }
    }

    /// K10 (#3890): `ui.documents` says which drawing each tab has open, and the entries follow
    /// their tabs when a tab moves.
    #[test]
    fn each_tab_keeps_its_open_drawing_and_says_which() {
        let mut a = app();
        two_sheet_drawing(&mut a);
        let drawing = a.session.drawing("test").unwrap();
        let expected = json!({"id": solidcraft_engine::doc::ids::encode(drawing.id), "name": drawing.name});
        new_design(&mut a);
        let drawings = |a: &mut SolveApp| {
            let reply = control(a, &json!({}));
            reply["documents"].as_array().unwrap().iter().map(|tab| tab["drawing"].clone()).collect::<Vec<_>>()
        };
        assert_eq!(drawings(&mut a), [expected.clone(), Value::Null]);
        control(&mut a, &json!({"action": "move", "from": 0, "to": 1}));
        assert_eq!(drawings(&mut a), [Value::Null, expected.clone()]);
        switch(&mut a, 0);
        assert_eq!(drawings(&mut a), [Value::Null, expected]);
    }

    /// An open drawing never locks model commands; a tab's sheet sketch stays in its tab.
    #[test]
    fn a_tabs_model_commands_run_with_its_drawing_open() {
        let mut a = app();
        a.preferences.workspace_follows_view = false;
        let [sheet, _] = two_sheet_drawing(&mut a);
        a.run("solid.sphere", json!({"diameter":4})).unwrap();
        assert!(a.session.open_drawing.is_some());
        crate::workspace::enter(&mut a, "drawing").unwrap();
        a.run("solid.sphere", json!({"diameter": 4})).unwrap();
        assert!(a.session.open_drawing.is_some(), "with the drawing still open");
        a.run("drawing.sketch.create", json!({"owner": solidcraft_engine::doc::ids::encode(sheet)})).unwrap();
        assert!(a.session.active_sheet_sketch.is_some(), "the sheet sketch is open");
        new_design(&mut a);
        a.run("solid.sphere", json!({"diameter":4})).unwrap();
        assert!(a.session.active_sheet_sketch.is_none(), "the other design has its own edit receiver");
        switch(&mut a, 0);
        assert!(a.session.active_sheet_sketch.is_some(), "the sheet sketch waits in its own design tab");
        crate::workspace::enter(&mut a, "drawing").unwrap();
        a.run("sketch.finish", json!({})).unwrap();
        assert!(a.session.active_sheet_sketch.is_none());
        a.run("solid.sphere", json!({"diameter":4})).unwrap();
    }

    /// A delete waiting for its confirmation names features by ids every design reuses. A design
    /// opened or shown by another program while the card is up must lose nothing to its OK.
    #[test]
    fn a_delete_confirmation_stays_with_the_design_it_asked_about() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
        new_design(&mut h.app);
        h.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
        let second = h.app.session.doc.features.len();
        switch(&mut h.app, 0);
        let first = h.app.session.doc.features.len();
        let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Base").unwrap().id;
        h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Feature { id: sketch }]})).unwrap();
        crate::delete::delete_selection(&mut h.app);
        h.frames(2);
        assert!(h.app.menu.confirm.is_some(), "asks first");

        assert_eq!(h.call("engine.execute", json!({"command": "view.next_tab"}))["ok"], true);
        h.frames(2);
        assert_eq!(h.app.docs.active, 1);
        assert_eq!(h.call("ui.confirm", json!({}))["result"]["pending"], Value::Null);
        assert_eq!(h.call("ui.confirm", json!({"accept": true}))["ok"], false, "nothing waits in the other design");
        assert_eq!(h.app.session.doc.features.len(), second, "OK deleted from the other design");

        switch(&mut h.app, 0);
        h.frames(2);
        assert_eq!(h.call("ui.confirm", json!({"accept": true}))["ok"], true, "the card waits for its own design");
        assert!(h.app.session.doc.features.len() < first);
    }

    /// #6990, case 2: what is picked in the browser (parts, canvases, joints, motion links, a
    /// section, timeline folders, and the timeline's Shift-click start) is named by numbers every design
    /// reuses. Each design keeps its own: the design switched to never sees the other one's, so
    /// Delete there acts on nothing of it, and switching back brings them back. A design shown
    /// only to draw its view window (`select_tab`) leaves them as they were. Only the parts were
    /// dropped before, also by that drawing.
    #[test]
    fn a_tab_switch_drops_the_browser_picks_of_the_other_design() {
        use solidcraft_engine::doc::ids::ObjectId;
        let mut a = app();
        a.run("component.create", json!({"name": "Bracket A"})).unwrap();
        a.run("solid.box", json!({"length": 30, "width": 20, "height": 10})).unwrap();
        new_design(&mut a);
        a.run("component.create", json!({"name": "Bracket B"})).unwrap();
        a.run("solid.box", json!({"length": 20, "width": 20, "height": 40})).unwrap();
        let second = a.docs.current_tab();
        switch(&mut a, 0);
        let first = a.docs.current_tab();
        a.tree.picked_components = vec![1];
        a.tree.picked_canvases = vec![ObjectId::numbered(3)];
        a.tree.picked_joints = vec![4];
        a.tree.picked_links = vec![0];
        a.tree.picked_section = Some((a.session.uid, crate::section_look_at::Section::Plane(1)));
        a.tree.picked_timeline_groups = vec![ObjectId::numbered(5)];
        a.tree.timeline_anchor = Some("f6".into());
        let picks = |a: &SolveApp| {
            let t = &a.tree;
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                t.picked_components,
                t.picked_canvases,
                t.picked_joints,
                t.picked_links,
                t.picked_section,
                t.picked_timeline_groups,
                t.timeline_anchor
            )
        };
        let picked = picks(&a);
        let none = "[] [] [] [] None [] None";
        // Shown only to draw its view window, the other design brings none of its own and
        // leaves this one's.
        assert!(select_tab(&mut a, second));
        assert_eq!(picks(&a), none, "the other design drawn sees this one's picks");
        assert!(select_tab(&mut a, first));
        assert_eq!(picks(&a), picked, "drawing the other design dropped this one's picks");
        switch(&mut a, 1);
        assert_eq!(picks(&a), none, "picks carried over to the other design");
        crate::delete::delete_selection(&mut a);
        assert!(a.menu.confirm.is_none(), "Delete in tab 2 asks about: {:?}", a.menu.confirm.as_ref().map(|c| (&c.params, &c.report)));
        switch(&mut a, 0);
        assert_eq!(picks(&a), picked, "switching back brings this design's picks back");
    }

    /// The offer to stand a just-opened file up belongs to that file's design (#6990): answered in
    /// another tab it turned that design's occurrence with the same number.
    #[test]
    fn a_tab_switch_keeps_the_stand_up_offer_with_its_design() {
        let dir = std::env::temp_dir().join(format!("solidcraft-stand-up-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tall_in_y.step").to_string_lossy().to_string();
        let mut src = app();
        src.run("solid.box", json!({"length": 10, "width": 40, "height": 5})).unwrap();
        src.run("file.export", json!({"path": path})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'")).unwrap();
        let tall = |a: &SolveApp| {
            let b = solidcraft_engine::view::bounds(&a.session).unwrap();
            b.max.z - b.min.z
        };
        let mut a = app();
        a.preferences.stand_up_unknown = crate::prefs::StandUpUnknown::Ask;
        a.run("component.create", json!({"name": "Post"})).unwrap();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 80})).unwrap();
        a.open_path(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(a.docs.count(), 2, "the file opened in its own tab");
        let file = a.docs.current_tab();
        let post = a.docs.slots[0].as_ref().unwrap().tab;
        let offered = a.stand_up.clone();
        assert!(offered.is_some(), "with its offer");
        a.stand_up_note_since = Some(3.0);
        // Shown only to draw its view window, the other design has no offer, and this one's keeps
        // its place and its time.
        assert!(select_tab(&mut a, post));
        assert_eq!(a.stand_up, None, "the other design drawn has this one's offer");
        assert!(select_tab(&mut a, file));
        assert_eq!((&a.stand_up, a.stand_up_note_since), (&offered, Some(3.0)));
        switch(&mut a, 0);
        assert_eq!(a.stand_up, None, "the offer carried over to the other design");
        assert!(crate::stand_up::stand_up(&mut a).is_err(), "nothing waits for an answer here");
        assert!((tall(&a) - 80.0).abs() < 1e-6, "the post was turned: {} mm tall", tall(&a));
        switch(&mut a, 1);
        assert_eq!(a.stand_up, offered, "switching back brings the file's offer back");
        crate::stand_up::stand_up(&mut a).unwrap();
        assert!((tall(&a) - 40.0).abs() < 1e-6, "the file is stood up: {} mm tall", tall(&a));
    }

    /// K10 (#3890): without "Keep dialogs and tools open when switching designs", a tab switch
    /// closes the Drawing workspace's panels, as it cancels a dialog. With it, a panel waits in its
    /// own tab and never shows in another.
    #[test]
    fn a_tab_switch_closes_the_drawing_panels_by_default() {
        for keep in [false, true] {
            let mut a = app();
            a.preferences.keep_work_on_tab_switch = keep;
            two_sheet_drawing(&mut a);
            crate::drawing_workspace::enter(&mut a, true).unwrap();
            a.drawing_workspace.settings_open = true;
            new_design(&mut a);
            assert!(!a.drawing_workspace.settings_open, "Sheet Settings stays out of the other tab");
            switch(&mut a, 0);
            assert_eq!(a.drawing_workspace.settings_open, keep, "keep: {keep}");
        }
    }

    /// K10 (#3890): a new design in one tab (`file.new`, as `doc.open` and `doc.recover`) starts
    /// that tab's Drawing workspace over and leaves the other tab's.
    #[test]
    fn opening_a_file_resets_only_that_tabs_drawing_page() {
        use crate::drawing_sheet_page::{active_sheet, select_sheet, set_zoom, zoom_percent};
        let ctx = egui::Context::default();
        let mut a = app();
        let [_, second] = two_sheet_drawing(&mut a);
        select_sheet(&mut a, second);
        set_zoom(&mut a, &ctx, 1.5);
        new_design(&mut a);
        let blank = zoom_percent(&a, &ctx);
        two_sheet_drawing(&mut a);
        set_zoom(&mut a, &ctx, 0.5);
        a.run("file.new", json!({})).unwrap();
        assert!((zoom_percent(&a, &ctx) - blank).abs() < 1e-3, "this tab starts over");
        switch(&mut a, 0);
        assert_eq!(active_sheet(&a), Some(second));
        assert!((zoom_percent(&a, &ctx) - 150.0).abs() < 1.0, "the other tab keeps its page");
    }

    /// K10 (#3890): a design opened into the blank tab starts its Drawing workspace over, as
    /// `doc.open` does: no panel or zoom is left from the blank design.
    #[test]
    fn adopting_a_design_resets_the_drawing_workspace() {
        let ctx = egui::Context::default();
        let mut a = app();
        let blank = crate::drawing_sheet_page::zoom_percent(&a, &ctx);
        a.drawing_workspace.settings_open = true;
        crate::drawing_sheet_page::set_zoom(&mut a, &ctx, 2.0);
        assert!(active_is_blank(&a));
        let mut design = solidcraft_engine_app::session();
        design.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(adopt(&mut a, design));
        assert_eq!(a.docs.count(), 1, "the blank tab took it");
        assert!(!a.drawing_workspace.settings_open);
        assert!((crate::drawing_sheet_page::zoom_percent(&a, &ctx) - blank).abs() < 1e-3);
    }

    /// K10 (#3890): a drawing edit is an unsaved change of its design: closing its tab asks once.
    #[test]
    fn closing_a_tab_with_an_unsaved_drawing_edit_asks_once() {
        let mut a = app();
        two_sheet_drawing(&mut a);
        new_design(&mut a);
        switch(&mut a, 0);
        a.session.mark_saved();
        assert!(!dirty(&a, 0));
        a.run("drawing.sheet.add", json!({"name": "Third sheet"})).unwrap();
        assert!(dirty(&a, 0));
        close(&mut a, 0, false);
        assert_eq!((a.docs.closing, a.docs.count()), (Some(0), 2));
        close(&mut a, 0, true);
        assert_eq!(a.docs.count(), 1);
    }

    /// C56: with "Keep dialogs and tools open when switching designs", a Parting Draft dialog
    /// waits in its own design as every dialog does (#9360): its plane, body and angle are there
    /// again when the tab is shown again, and the other design gets none of it. Without the
    /// preference the switch cancels it, as it cancels every dialog.
    #[test]
    fn a_parting_draft_dialog_waits_in_its_tab_with_the_preference() {
        use solidcraft_engine::Sel;
        use solidcraft_engine::doc::naming;
        for keep in [true, false] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.keep_work_on_tab_switch = keep;
            h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [-20, -15, 0], "body_name": "Part"})).unwrap();
            let state = h.app.session.model.state();
            let part = state.body("Part").unwrap();
            let point = cad_values::Vec3::new(0.0, 0.0, 0.0);
            let name = naming::face_name_at_body(part, point).unwrap();
            let (index, _) = naming::face_on_body(part, &name, point).unwrap();
            h.app.session.selection = vec![Sel::Face { body: "Part".into(), index, point }];
            h.app.start("solid.parting_draft");
            h.frames(2);
            if let Some(crate::dialogs::Kind::PartingDraft { angle, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                *angle = "2 deg".into();
            } else {
                panic!("no Parting Draft dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.kind));
            }
            let picks: Vec<_> = h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.items.clone()).collect();
            new_design(&mut h.app);
            h.frames(2);
            assert!(h.app.dialog.is_none(), "the other design gets no dialog (keep: {keep})");
            switch(&mut h.app, 0);
            h.frames(2);
            match (keep, h.app.dialog.as_ref()) {
                (true, Some(d)) => {
                    assert!(matches!(&d.kind, crate::dialogs::Kind::PartingDraft { angle, .. } if angle == "2 deg"), "{:?}", d.kind);
                    assert_eq!(d.inputs.iter().map(|i| i.items.clone()).collect::<Vec<_>>(), picks, "its picks are as they were");
                }
                (false, None) => {}
                (keep, d) => panic!("keep: {keep}, dialog: {:?}", d.map(|d| &d.kind)),
            }
        }
    }

    /// Leave the synchronous worker's answer in its channel, as if it finished just
    /// before the next frame. A held click keeps the panel from accepting it early.
    fn pending_cable_apply(h: &mut crate::scenario::Harness) {
        h.app.start("route.create");
        let d = h.app.cable_route.as_mut().unwrap();
        d.flexible = false;
        d.body = false;
        for x in [0.0, 50.0] {
            d.pick_point(Vec::new(), "Root".into(), cad_values::Vec3::new(x, 0.0, 30.0));
        }
        h.frames(3);
        let mut d = h.app.cable_route.take().unwrap();
        assert!(d.can_apply(), "{:?}", d.error);
        d.apply();
        d.start_if_needed(&h.app, &h.ctx);
        assert!(d.busy && d.applying);
        h.app.cable_route = Some(d);
    }

    #[test]
    fn cable_apply_survives_home_and_new_tab_buttons() {
        for handle in ["appbar:home", "tab:new"] {
            let mut h = design_open();
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let path = h.dir.join("Harness.sc");
            h.app.run("file.save_as", json!({"path":path})).unwrap();
            let undo = h.app.session.undo.len();
            pending_cable_apply(&mut h);
            let pos = crate::scenario::handle_at(handle).unwrap();
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            h.frame_with(vec![egui::Event::PointerMoved(pos), button(true)]);
            assert!(cable_applying(&h.app, 0));
            h.frame_with(vec![button(false)]);
            h.frame();
            assert!(!h.app.home.open, "{handle} must not hide the pending Apply");
            assert_eq!(h.app.session.undo.len(), undo + 1);
            assert_eq!(h.app.session.doc.cable_routes.len(), 1);
            assert!(h.app.session.is_dirty());
            h.step(&json!({"click":{"handle":handle}})).unwrap();
            assert!(h.app.home.open, "Home works again once Apply is in");
            h.step(&json!({"click":{"handle":"home:save"}})).unwrap();
            assert!(!h.app.home.open && !h.app.session.is_dirty());
            assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap().cable_routes.len(), 1);
        }
    }

    #[test]
    fn a_client_cannot_switch_away_from_a_confirmed_cable() {
        let mut h = design_open();
        let other = h.app.session.document_id.clone();
        let text = h.app.session.doc.to_json();
        open_tab(&mut h.app, Session::default()).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("file.save_as", json!({"path":h.dir.join("Harness.sc")})).unwrap();
        let uid = h.app.session.uid;
        let undo = h.app.session.undo.len();
        pending_cable_apply(&mut h);
        let new = json!({"command":"file.new","params":{}});
        for (method, params) in [
            ("document.import", json!({"text":text})),
            ("engine.execute", new.clone()),
            ("command", json!({"command":"file.new","params":{"new_tab":true}})),
            ("engine.batch", json!({"commands":[new]})),
            ("engine.script", json!([new])),
            ("engine.execute", json!({"command":"document.activate","params":{"document_id":other}})),
            ("engine.execute", json!({"command":"view.previous_tab"})),
        ] {
            let (request, reply) = crate::control::ControlRequest::new(method, params);
            h.app.run_control(&h.ctx, request);
            let result = reply.try_recv().unwrap();
            assert_eq!(h.app.session.uid, uid, "{method}: {result}");
            assert_eq!(result["error"], tr!(h.app, "ui.cable.finish_first"), "{method}: {result}");
            assert!(cable_applying(&h.app, 1) && h.app.docs.count() == 2);
        }
        h.frames(3);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert_eq!(h.app.session.doc.cable_routes.len(), 1);
        let reply = h.call_queued("document.import", json!({"text":text})).0;
        assert_eq!(reply["ok"], true, "{reply}");
        let kept = h.app.docs.background().find(|s| s.uid == uid).unwrap();
        assert!(kept.is_dirty() && kept.doc.cable_routes.len() == 1);
    }

    #[test]
    fn cable_apply_blocks_only_a_visible_switch_after_a_background_close() {
        let mut h = design_open();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let mut next = Session::default();
        next.mark_saved();
        let request = json!({"then_activate":next.document_id});
        open_tab_behind(&mut h.app, next).unwrap();
        let target = h.app.docs.slot(1).unwrap().tab;
        let mut working = Session::default();
        working.mark_saved();
        open_tab_behind(&mut h.app, working).unwrap();
        let closing = h.app.docs.slot(1).unwrap().tab;
        let shown = h.app.docs.active_tab();
        pending_cable_apply(&mut h);
        let a = h.app.as_mut();
        a.preferences.agent_shared_session = true;
        a.agent_chat.start_test_turn(&a.session, Some(closing));
        let turn = a.agent_chat.active_turn().unwrap();
        a.preferences.agent_follow_opened_tabs = true;
        let err = close_clean_tab(a, closing, &request, Some(&turn)).unwrap_err();
        assert_eq!(err, tr!(a, "ui.cable.finish_first"));
        assert!(a.docs.tab_open(closing));
        assert_eq!(a.agent_chat.target_tab(), Some(closing));

        a.preferences.agent_follow_opened_tabs = false;
        close_clean_tab(a, closing, &request, Some(&turn)).unwrap();
        assert!(!a.docs.tab_open(closing));
        assert_eq!(a.agent_chat.target_tab(), Some(target));
        assert_eq!(a.docs.current_tab(), shown);
        assert!(cable_applying(a, a.docs.active));
        h.frames(3);
        assert_eq!(h.app.session.doc.cable_routes.len(), 1);
    }

    #[test]
    fn a_pending_cable_apply_survives_starting_an_export_or_another_tool() {
        let mut h = design_open();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        pending_cable_apply(&mut h);
        let perspective = h.app.ui.perspective;
        h.app.start("view.perspective");
        assert_ne!(h.app.ui.perspective, perspective);
        for id in ["file.export_step", "solid.move", "route.create"] {
            h.app.start(id);
            assert!(cable_applying(&h.app, h.app.docs.active), "{id}");
            assert!(h.app.file_picker.is_none());
        }
        h.frames(3);
        assert_eq!(h.app.session.doc.cable_routes.len(), 1);
    }

    #[test]
    fn cable_apply_refuses_home_and_sample_requests() {
        for params in [json!({"open":true}), json!({"sample":0})] {
            let mut h = design_open();
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let uid = h.app.session.uid;
            pending_cable_apply(&mut h);
            let answer = h.call("ui.home", params);
            assert_eq!(answer["ok"], false, "{answer}");
            assert!(!h.app.home.open);
            assert_eq!(h.app.session.uid, uid);
            assert_eq!(h.app.session.doc.cable_routes.len(), 1);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cable_apply_keeps_a_finishing_open_behind_even_on_cancel() {
        for cancel in [false, true] {
            let mut h = design_open();
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let (uid, undo) = (h.app.session.uid, h.app.session.undo.len());
            let path = h.dir.join("Other.sc");
            solidcraft_engine_app::session().execute("file.save", &json!({"path":path})).unwrap();
            let (started, worker) = std::sync::mpsc::channel();
            let (release, gate) = std::sync::mpsc::channel();
            h.app.file_load.worker_gate = Some((started, gate));
            crate::file_load::begin(&mut h.app, path.to_str().unwrap(), false);
            worker.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
            pending_cable_apply(&mut h);
            // Poll only Open, as at the start of a frame, before the panel sees Cancel.
            release.send(()).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !h.app.file_load.idle() {
                assert!(std::time::Instant::now() < deadline, "the file lands without waiting for Apply");
                crate::file_load::tick(&mut h.app, &h.ctx);
                std::thread::yield_now();
            }
            assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 0));
            assert!(cable_applying(&h.app, 0));
            if cancel {
                let pos = crate::scenario::handle_at("dialog:cancel").unwrap();
                let button =
                    |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                h.frame_with(vec![egui::Event::PointerMoved(pos), button(true)]);
                h.frame_with(vec![button(false)]);
            }
            h.frames(2);
            assert!(h.app.cable_route.is_none());
            assert_eq!(h.app.session.uid, uid);
            assert_eq!(h.app.session.undo.len(), undo + usize::from(!cancel));
            assert_eq!(h.app.session.doc.cable_routes.len(), usize::from(!cancel));
            switch(&mut h.app, 1);
            assert_eq!(h.app.session.path.as_deref(), path.to_str());
            assert!(h.app.session.doc.cable_routes.is_empty() && !h.app.session.is_dirty());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cable_apply_keeps_a_queued_reopen_from_switching_tabs() {
        let mut h = design_open();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        pending_cable_apply(&mut h);
        // The first open has just landed behind this design. The next queued
        // request for that same path can reuse its tab without a worker.
        let mut other = solidcraft_engine_app::session();
        other.path = Some("Other.sc".into());
        open_tab_behind(&mut h.app, other).unwrap();
        let request = crate::file_load::open_request(&h.app, "Other.sc");
        h.app.file_load.queued.push_back(request);
        crate::file_load::tick(&mut h.app, &h.ctx);
        assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 0));
        assert!(h.app.file_load.idle() && cable_applying(&h.app, 0));
        h.frame();
        assert_eq!(h.app.session.doc.cable_routes.len(), 1);
        assert!(reuse_path(&mut h.app, "Other.sc").unwrap());
        assert_eq!(h.app.docs.active, 1);
    }

    #[test]
    fn a_confirmed_cable_is_unsaved_even_before_the_session_changes() {
        let mut h = design_open();
        let path = h.dir.join("Harness.sc");
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("file.save_as", json!({"path":path})).unwrap();
        let before = std::fs::read(&path).unwrap();
        let uid = h.app.session.uid;
        h.app.start("route.create");
        // A conflict can send a pending Save and Close to Save As instead.
        h.app.docs.closing = Some(0);
        h.app.docs.saving = true;
        h.app.disk_prompt = true;
        crate::open_elsewhere::answer_disk(&mut h.app, crate::open_elsewhere::DiskAnswer::SaveCopy);
        assert!(!h.app.docs.save_prompt_busy() && !saving_to_close(&h.app) && !h.app.file_picker_busy());
        let d = h.app.cable_route.as_mut().unwrap();
        d.flexible = false;
        d.body = false;
        for x in [0.0, 50.0] {
            d.pick_point(Vec::new(), "Root".into(), cad_values::Vec3::new(x, 0.0, 30.0));
        }
        crate::cable_route::tick(&mut h.app, &h.ctx);
        // The synchronous worker has finished, but its result is still in the channel.
        let mut d = h.app.cable_route.take().unwrap();
        assert!(d.can_apply(), "{:?}", d.error);
        d.apply();
        d.start_if_needed(&h.app, &h.ctx);
        assert!(d.busy && d.applying);
        h.app.cable_route = Some(d);
        assert!(!h.app.session.is_dirty());
        assert!(any_dirty(&h.app) && tabs_info(&h.app)[0].1);
        assert_eq!(h.app.run("document.list", json!({})).unwrap()["documents"][0]["dirty"], true);
        assert_eq!(h.app.run("file.save_all", json!({})).unwrap()["skipped"][0]["reason"], "busy");
        h.app.start("file.save");
        h.app.start("file.save_as");
        assert!(!crate::save_job::start(&mut h.app, "file.save", json!({})));
        assert!(!h.app.file_picker_busy());
        assert!(close_clean(&mut h.app, &json!({})).is_err());
        assert!(check_close_without_prompt(&h.app, None, false).is_err());
        assert!(check_quit_without_prompt(&h.app, false).is_err());
        assert!(check_quit_without_prompt(&h.app, true).is_ok());
        revert(&mut h.app);
        assert!(!h.app.docs.reverting && !h.app.file_load.busy());
        close(&mut h.app, 0, false);
        request_quit(&mut h.app);
        assert!(!h.app.quit_requested && !h.app.docs.save_prompt_busy());
        // Nor may a previous save completing now discard this change.
        h.app.docs.closing = Some(0);
        h.app.docs.saving = true;
        saved_for_close(&mut h.app);
        assert!(!h.app.docs.save_prompt_busy());
        assert_eq!(h.app.session.uid, uid);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(h.app.session.doc.cable_routes.is_empty());
        crate::cable_route::tick(&mut h.app, &h.ctx);
        assert!(h.app.cable_route.is_none() && h.app.session.is_dirty());
        crate::toolbar::save(&mut h.app);
        crate::save_job::tick(&mut h.app, true);
        assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(&path).unwrap()).unwrap().cable_routes.len(), 1);
        request_quit(&mut h.app);
        assert!(h.app.quit_requested);
    }

    #[test]
    fn closing_other_tabs_does_not_switch_away_from_a_cable_apply() {
        let mut h = design_open();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let first = h.app.docs.active_tab();
        new_tab(&mut h.app);
        let route = h.app.docs.active_tab();
        new_tab(&mut h.app);
        switch(&mut h.app, 1);
        h.app.start("route.create");
        h.app.cable_route.as_mut().unwrap().applying = true;
        for single in [false, true] {
            h.app.preferences.save_prompt_one_at_a_time = single;
            close_many(&mut h.app, vec![0, 1, 2]);
            request_quit(&mut h.app);
            assert_eq!(h.app.docs.count(), 3, "not even the last clean tab closed");
            assert!(!h.app.docs.save_prompt_busy() && !h.app.quit_requested);
        }
        save_tab(&mut h.app, 0, false);
        close(&mut h.app, 0, false);
        assert_eq!(h.app.docs.closing, Some(0));
        answer_prompt(&mut h.app, Answer::Save);
        assert!(!h.app.docs.save_prompt_busy() && !h.app.file_picker_busy());
        close(&mut h.app, 2, false);
        assert_eq!(h.app.docs.count(), 2);
        assert_eq!(h.app.docs.current_tab(), route);
        // A detached window can temporarily show another tab without cancelling the job.
        assert!(select_tab(&mut h.app, first));
        assert!(tabs_info(&h.app)[1].1);
        // A save started before Apply finishes while the cable tab is in the background.
        h.app.docs.closing = Some(1);
        h.app.docs.saving = true;
        saved_for_close(&mut h.app);
        assert!(!h.app.docs.save_prompt_busy() && !saving_to_close(&h.app));
        assert_eq!((h.app.docs.count(), h.app.docs.current_tab()), (2, first));
        assert!(cable_applying(&h.app, 1));
        assert!(close_clean_tab(&mut h.app, route, &json!({}), None).is_err());
        assert!(check_quit_without_prompt(&h.app, false).is_err());
        assert!(select_tab(&mut h.app, route));
        assert!(h.app.cable_route.as_ref().unwrap().applying);
        crate::cable_route::cancel(&mut h.app);
        close(&mut h.app, 1, false);
        assert_eq!(h.app.docs.current_tab(), first);
    }

    #[test]
    fn a_cable_route_draft_waits_in_its_own_tab_but_not_its_drag_or_apply() {
        for (keep, applying) in [(true, false), (false, false), (true, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.keep_work_on_tab_switch = keep;
            h.app.run("solid.box", json!({"length":10, "width":10, "height":10})).unwrap();
            h.app.start("route.create");
            let draft = h.app.cable_route.as_mut().unwrap();
            let point = cad_values::Vec3::new(0.0, 0.0, 20.0);
            draft.pick_point(Vec::new(), "Root".into(), point);
            draft.drag_anchor(0, cad_values::Vec3::new(0.0, 10.0, 20.0));
            draft.applying = applying;
            new_design(&mut h.app);
            assert!(h.app.cable_route.is_none(), "the new design did not inherit the draft");
            switch(&mut h.app, 0);
            h.frames(2);
            assert_eq!(h.app.cable_route.is_some(), keep && !applying);
            if let Some(draft) = &h.app.cable_route {
                assert!(!draft.dragging);
                assert_eq!(draft.anchors[0].point, Some(point));
            }
            assert!(h.app.session.doc.cable_routes.is_empty());
        }
    }

    /// #9360: a feature being edited keeps its history rolled back to it in its own design only,
    /// and its Cancel, after the switch back, puts that design's history back.
    #[test]
    fn a_feature_edit_waits_in_its_tab_and_cancels_there() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.keep_work_on_tab_switch = true;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 30})).unwrap();
        let features = h.app.session.doc.features.len();
        let first = h.app.session.doc.features.first().map(|f| f.id).unwrap();
        h.call("ui.editFeature", json!({"feature": first}));
        h.frames(3);
        let editing = |h: &crate::scenario::Harness| h.app.dialog.as_ref().and_then(|d| d.editing).map(|(id, _)| id);
        assert_eq!(editing(&h), Some(first), "the first box's dialog is open");
        let marker = h.app.session.doc.marker;
        let editor_source = h.app.editing_state.as_ref().unwrap().source.authoring_revision();
        new_design(&mut h.app);
        h.frames(2);
        assert!(h.app.dialog.is_none() && h.app.editing_state.is_none());
        assert!(h.app.session.doc.features.is_empty() && h.app.session.doc.marker.is_none(), "the new design is untouched");
        // Returning from a design with a much newer display revision must not
        // turn the saved editor source into a different authoring history.
        h.app.session.invalidate_view(h.app.session.revision + 10_000);
        switch(&mut h.app, 0);
        h.frames(2);
        assert_eq!(editing(&h), Some(first), "the edit is open again");
        assert_eq!(h.app.session.doc.marker, marker, "with the history where the edit left it");
        assert_eq!(h.app.editing_state.as_ref().unwrap().source.authoring_revision(), editor_source);
        crate::dialogs::cancel(&mut h.app);
        assert!(h.app.dialog.is_none());
        assert_eq!((h.app.session.doc.features.len(), h.app.session.doc.marker), (features, None), "Cancel puts the history back");
    }

    /// Reverting to a file that is gone names the file as it is in German: a file named like an
    /// engine sentence is not translated.
    #[test]
    fn german_revert_status_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence, "the sample is a known engine sentence");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let path = h.dir.join(format!("{sentence}sc")).to_string_lossy().into_owned();
        h.app.session.path = Some(path.clone());
        revert(&mut h.app);
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(said, format!("{path}: Zurücksetzen ist nicht möglich, die Datei existiert nicht mehr"));
        assert!(!said.contains(&stitch), "{said}");
    }

    #[test]
    fn idle_tab_closes_immediately_without_busy_prompt() {
        let mut a = app();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        assert!(!tab_assistant_busy(&a, 0) && !tab_assistant_busy(&a, 1));
        close(&mut a, 0, false);
        assert!(a.docs.closing_busy.is_none() && a.docs.closing.is_none());
        assert_eq!(a.docs.count(), 1);
    }

    #[test]
    fn busy_shared_session_tab_prompts_without_stopping_turn() {
        let mut a = app();
        a.preferences.agent_shared_session = true;
        let tab0 = a.docs.active_tab();
        a.agent_chat.start_test_turn(&a.session, Some(tab0));
        let turn_active = a.agent_chat.active_turn().unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        assert!(tab_assistant_busy(&a, 0) && !tab_assistant_busy(&a, 1));

        // Closing the idle active tab closes immediately without interrupting tab 0's turn.
        close(&mut a, 1, false);
        assert!(a.docs.closing_busy.is_none());
        assert_eq!(a.docs.count(), 1);
        assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed) && !a.agent_chat.is_stopped());

        // Closing the busy background tab prompts without cancelling or stopping the turn.
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        close(&mut a, 0, false);
        assert_eq!(a.docs.closing_busy, Some(0));
        assert_eq!(a.docs.count(), 2);
        assert!(a.agent_chat.has_active_turn());
        assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(a.agent_chat.state(), crate::agent_chat::State::Busy);
        assert!(!a.agent_chat.is_stopped());

        // Active shared-session turn with `target_tab == None` also prompts, unless `following_document`.
        let mut b = app();
        b.preferences.agent_shared_session = true;
        b.agent_chat.start_test_turn(&b.session, None);
        assert!(tab_assistant_busy(&b, 0));
        close(&mut b, 0, false);
        assert_eq!(b.docs.closing_busy, Some(0));
        assert!(!b.agent_chat.is_stopped());
        b.docs.closing_busy = None;
        b.agent_chat.following_document = true;
        assert!(!tab_assistant_busy(&b, 0));
    }

    #[test]
    fn document_close_closes_a_tab_whose_assistant_is_busy_while_the_tab_x_still_asks() {
        let mut a = app();
        a.preferences.agent_shared_session = false;
        a.agent_chat.start_test_turn(&a.session, None);
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        switch(&mut a, 0);
        assert!(tab_assistant_busy(&a, 0));

        // Clicking the busy tab's × still asks first.
        close(&mut a, 0, false);
        assert_eq!(a.docs.closing_busy, Some(0));
        assert_eq!(a.docs.count(), 2);
        a.docs.closing_busy = None;

        // `document.close` (agents) closes it without the question.
        close_clean(&mut a, &json!({})).unwrap();
        assert_eq!(a.docs.count(), 1);
        assert!(a.docs.closing_busy.is_none() && a.docs.busy_close_confirmed.is_none());
    }

    #[test]
    fn document_close_returns_to_previously_active_mru_tab_instead_of_neighbour() {
        let mut a = app();
        a.session.doc_mut().name = "TabA".into();
        a.session.mark_saved();
        let id_a = a.session.document_id.clone();

        let mut b = Session::default();
        b.doc_mut().name = "TabB".into();
        b.mark_saved();
        open_tab(&mut a, b).unwrap();

        let mut c = Session::default();
        c.doc_mut().name = "TabC".into();
        c.mark_saved();
        open_tab(&mut a, c).unwrap();

        // Return focus to TabA, then open TabD at the end of the strip (neighbour of TabD is TabC).
        switch(&mut a, 0);
        assert_eq!(a.session.document_id, id_a);

        let mut d = Session::default();
        d.doc_mut().name = "TabD".into();
        d.mark_saved();
        let id_d = d.document_id.clone();
        open_tab(&mut a, d).unwrap();
        assert_eq!(a.docs.count(), 4);
        assert_eq!(a.session.document_id, id_d);

        let reply = close_clean(&mut a, &json!({})).unwrap();
        assert_eq!(reply["closed_document_id"], id_d, "{reply}");
        assert_eq!(reply["document_id"], id_a, "{reply}");
        assert_eq!(reply["active_document_id"], id_a, "{reply}");
        assert_eq!(reply["documents"], 3, "{reply}");
        assert_eq!(a.session.document_id, id_a);
    }

    #[test]
    fn document_close_honors_then_activate_and_rejects_invalid_targets() {
        let mut a = app();
        a.session.doc_mut().name = "TabA".into();
        a.session.mark_saved();
        let id_a = a.session.document_id.clone();

        let mut b = Session::default();
        b.doc_mut().name = "TabB".into();
        b.mark_saved();
        let id_b = b.document_id.clone();
        open_tab(&mut a, b).unwrap();

        let mut c = Session::default();
        c.doc_mut().name = "TabC".into();
        c.mark_saved();
        let id_c = c.document_id.clone();
        open_tab(&mut a, c).unwrap();

        switch(&mut a, 0);
        switch(&mut a, 2);
        assert_eq!(a.session.document_id, id_c);

        for target in [id_c.as_str(), "no-such-doc"] {
            let err = close_clean(&mut a, &json!({"then_activate": target})).unwrap_err();
            assert!(!err.is_empty());
            assert_eq!(a.docs.count(), 3);
            assert_eq!(a.session.document_id, id_c);
        }

        let reply = close_clean(&mut a, &json!({"then_activate": id_b})).unwrap();
        assert_eq!(reply["closed_document_id"], id_c, "{reply}");
        assert_eq!(reply["document_id"], id_b, "{reply}");
        assert_eq!(reply["active_document_id"], id_b, "{reply}");
        assert_eq!(a.session.document_id, id_b);

        // Background close with `then_activate` closes TabA and switches from TabD to TabB.
        let mut d = Session::default();
        d.doc_mut().name = "TabD".into();
        d.mark_saved();
        let id_d = d.document_id.clone();
        open_tab(&mut a, d).unwrap();
        assert_eq!(a.session.document_id, id_d);
        let tab_a = a.docs.slot(0).expect("TabA slot").tab;
        let bg = close_clean_tab(&mut a, tab_a, &json!({"then_activate": id_b}), None).unwrap();
        assert_eq!(bg["closed_document_id"], id_a, "{bg}");
        assert_eq!(bg["document_id"], id_b, "{bg}");
        assert_eq!(bg["active_document_id"], id_b, "{bg}");
        assert_eq!(a.session.document_id, id_b);
    }

    /// The Assistant turn attached to a background tab (it opened or showed that design behind the
    /// active one) may close it once nothing of it runs there: the turn goes on in the tab shown.
    /// Another caller is told which rule keeps the tab open, and a call still waiting is named.
    #[test]
    fn the_turn_attached_to_a_background_tab_may_close_it() {
        let mut a = app();
        a.preferences.agent_shared_session = true;
        let main_tab = a.docs.active_tab();
        let mut b = Session::default();
        b.mark_saved();
        let id_b = b.document_id.clone();
        open_tab_behind(&mut a, b).unwrap();
        let tab_b = a.docs.slot(1).expect("background slot").tab;
        a.agent_chat.start_test_turn(&a.session, Some(tab_b));
        let turn = a.agent_chat.active_turn().unwrap();

        let other = close_clean_tab(&mut a, tab_b, &json!({"document_id": id_b}), None).unwrap_err();
        assert!(other.contains("attached to that tab"), "{other}");

        let (mut waiting, _reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {}}));
        waiting.chat_turn = Some(turn.clone());
        a.docs.slot_for_tab_mut(tab_b).unwrap().jobs.chat_jobs.held.push_back(waiting);
        let busy = close_clean_tab(&mut a, tab_b, &json!({"document_id": id_b}), Some(&turn)).unwrap_err();
        assert!(busy.contains("`solid.box`"), "{busy}");
        a.docs.slot_for_tab_mut(tab_b).unwrap().jobs.chat_jobs.held.clear();

        let closed = close_clean_tab(&mut a, tab_b, &json!({"document_id": id_b}), Some(&turn)).unwrap();
        assert_eq!(closed["closed_document_id"], id_b, "{closed}");
        assert_eq!(a.docs.count(), 1);
        assert_eq!(a.docs.closing_busy, None, "no confirmation is asked");
        assert!(turn.load(std::sync::atomic::Ordering::Relaxed), "the turn goes on");
        assert_eq!(a.agent_chat.target_tab(), Some(main_tab), "in the tab shown");
    }

    /// `then_activate` names where the Assistant goes on. It changes the tab shown only when the
    /// Assistant shows the tabs it opens; a client that is no Assistant turn still shows the one it names.
    #[test]
    fn an_assistant_working_behind_does_not_change_the_tab_shown_as_it_closes_one() {
        for follows in [false, true] {
            let mut a = app();
            a.preferences.agent_shared_session = true;
            a.preferences.agent_follow_opened_tabs = follows;
            let mut first_bg = Session::default();
            first_bg.mark_saved();
            let id_first = first_bg.document_id.clone();
            open_tab_behind(&mut a, first_bg).unwrap();
            let tab_first = a.docs.slot(1).expect("first background slot").tab;

            let mut working_bg = Session::default();
            working_bg.mark_saved();
            open_tab_behind(&mut a, working_bg).unwrap();
            let tab_working = a.docs.slot(1).expect("a tab opened behind goes next to the one shown").tab;
            let shown_tab = a.docs.active_tab();

            a.agent_chat.start_test_turn(&a.session, Some(tab_working));
            let turn = a.agent_chat.active_turn().unwrap();
            close_clean_tab(&mut a, tab_working, &json!({"then_activate": id_first}), Some(&turn)).unwrap();
            assert_eq!(a.docs.current_tab(), if follows { tab_first } else { shown_tab }, "follows {follows}");
            assert!(turn.load(std::sync::atomic::Ordering::Relaxed));
            assert_eq!(a.agent_chat.target_tab(), Some(tab_first), "follows {follows}: turn goes on there");
        }
        let mut a = app();
        let mut first_bg = Session::default();
        first_bg.mark_saved();
        let id_first = first_bg.document_id.clone();
        open_tab_behind(&mut a, first_bg).unwrap();
        let mut extra_bg = Session::default();
        extra_bg.mark_saved();
        open_tab_behind(&mut a, extra_bg).unwrap();
        let extra_tab = a.docs.slot(1).expect("extra background slot").tab;
        close_clean_tab(&mut a, extra_tab, &json!({"then_activate": id_first}), None).unwrap();
        assert_eq!(a.session.document_id, id_first, "asked for by a client of its own");
    }

    #[test]
    fn an_assistant_closing_behind_with_follow_off_replies_with_its_own_active_document_id() {
        let mut a = app();
        a.preferences.agent_shared_session = true;
        a.preferences.agent_follow_opened_tabs = false;
        let id_shown = a.session.document_id.clone();

        let mut working_bg = Session::default();
        working_bg.mark_saved();
        let id_working = working_bg.document_id.clone();
        open_tab_behind(&mut a, working_bg).unwrap();

        let mut extra_bg = Session::default();
        extra_bg.mark_saved();
        let id_extra = extra_bg.document_id.clone();
        open_tab_behind(&mut a, extra_bg).unwrap();
        let tab_extra = a.docs.slot(1).expect("extra background slot").tab;
        let tab_working = a.docs.slot(2).expect("working background slot").tab;

        a.agent_chat.start_test_turn(&a.session, Some(tab_working));
        let turn = a.agent_chat.active_turn().unwrap();
        let closed = crate::agent_chat::with_tool_request(&mut a, Some(&turn), |app| {
            close_clean_tab(app, tab_extra, &json!({"document_id": id_extra}), Some(&turn)).unwrap()
        });
        assert_eq!(a.session.document_id, id_shown, "shown tab stays untouched");
        assert_eq!(closed["document_id"], id_working, "reply follows the turn, not the shown tab: {closed}");
        assert_eq!(closed["active_document_id"], id_working, "reply active_document_id follows the turn: {closed}");
        let listed = crate::agent_chat::with_tool_request(&mut a, Some(&turn), |app| command(app, "document.list", &json!({})).unwrap());
        assert_eq!(listed["active_document_id"], closed["active_document_id"], "{listed}");
    }

    #[test]
    fn an_assistant_working_behind_closing_another_tab_moves_to_then_activate() {
        let mut a = app();
        a.preferences.agent_shared_session = true;
        a.preferences.agent_follow_opened_tabs = false;
        let shown_tab = a.docs.active_tab();

        let mut target_bg = Session::default();
        target_bg.mark_saved();
        let id_target = target_bg.document_id.clone();
        open_tab_behind(&mut a, target_bg).unwrap();

        let mut closing_bg = Session::default();
        closing_bg.mark_saved();
        open_tab_behind(&mut a, closing_bg).unwrap();

        let mut working_bg = Session::default();
        working_bg.mark_saved();
        open_tab_behind(&mut a, working_bg).unwrap();

        let tab_working = a.docs.slot(1).expect("working slot").tab;
        let tab_closing = a.docs.slot(2).expect("closing slot").tab;
        let tab_target = a.docs.slot(3).expect("target slot").tab;

        a.agent_chat.start_test_turn(&a.session, Some(tab_working));
        let turn = a.agent_chat.active_turn().unwrap();
        let closed = crate::agent_chat::with_tool_request(&mut a, Some(&turn), |app| {
            close_clean_tab(app, tab_closing, &json!({"then_activate": id_target}), Some(&turn)).unwrap()
        });
        assert_eq!(a.docs.current_tab(), shown_tab, "shown tab does not move when Follow is off");
        assert!(turn.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(a.agent_chat.target_tab(), Some(tab_target), "turn moves onto then_activate even when closing another tab");
        assert_eq!(closed["document_id"], id_target, "{closed}");
        assert_eq!(closed["active_document_id"], id_target, "{closed}");
        let listed = crate::agent_chat::with_tool_request(&mut a, Some(&turn), |app| command(app, "document.list", &json!({})).unwrap());
        assert_eq!(listed["active_document_id"], closed["active_document_id"], "{listed}");
    }

    /// `document.close` with `discard: true` closes a design with unsaved changes, behind the shown
    /// one or shown, without a save prompt. It lifts that refusal only: a mismatched
    /// `document_id`, an open save prompt and an Assistant call waiting on the tab still keep it
    /// open with its changes, and the default still refuses.
    #[test]
    fn document_close_discard_drops_unsaved_changes_and_keeps_the_other_guards() {
        let mut a = app();
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let id_a = a.session.document_id.clone();
        let mut b = solidcraft_engine_app::session();
        b.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        let id_b = b.document_id.clone();
        open_tab_behind(&mut a, b).unwrap();
        let tab_b = a.docs.slot(1).expect("background slot").tab;
        assert!(dirty(&a, 0) && dirty(&a, 1));

        for p in [json!({"document_id": id_b}), json!({"document_id": id_b, "discard": false})] {
            let err = close_clean_tab(&mut a, tab_b, &p, None).unwrap_err();
            assert!(err.contains("unsaved") && err.contains("discard: true"), "{p}: {err}");
        }
        let err = close_clean_tab(&mut a, tab_b, &json!({"document_id": id_a, "discard": true}), None).unwrap_err();
        assert!(err.contains("nothing was closed"), "{err}");
        a.docs.closing = Some(0);
        assert!(close_clean_tab(&mut a, tab_b, &json!({"discard": true}), None).is_err(), "a save prompt is open");
        assert!(close_clean(&mut a, &json!({"discard": true})).is_err(), "a save prompt is open");
        a.docs.closing = None;
        let (mut waiting, _reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {}}));
        waiting.chat_turn = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)));
        a.docs.slot_for_tab_mut(tab_b).unwrap().jobs.chat_jobs.held.push_back(waiting);
        let err = close_clean_tab(&mut a, tab_b, &json!({"discard": true}), None).unwrap_err();
        assert!(err.contains("`solid.box`"), "{err}");
        a.docs.slot_for_tab_mut(tab_b).unwrap().jobs.chat_jobs.held.clear();
        assert_eq!(a.docs.count(), 2);
        assert!(dirty(&a, 0) && dirty(&a, 1), "nothing was thrown away");

        let closed = close_clean_tab(&mut a, tab_b, &json!({"document_id": id_b, "discard": true}), None).unwrap();
        assert_eq!(closed["closed_document_id"], id_b, "{closed}");
        assert_eq!(closed["document_id"], id_a, "{closed}");
        assert_eq!(a.docs.count(), 1);
        assert!(a.docs.closing.is_none() && a.docs.closing_busy.is_none(), "no question was asked");
        assert!(dirty(&a, 0), "the shown design keeps its changes");

        // The shown design, the last one: a blank design takes its place.
        let err = close_clean(&mut a, &json!({"document_id": id_a})).unwrap_err();
        assert!(err.contains("unsaved"), "{err}");
        let closed = close_clean(&mut a, &json!({"document_id": id_a, "discard": true})).unwrap();
        assert_eq!(closed["closed_document_id"], id_a, "{closed}");
        assert!(active_is_blank(&a) && a.docs.closing.is_none());
    }

    #[test]
    fn busy_per_tab_session_prompts_without_stopping_turn() {
        let mut a = app();
        a.preferences.agent_shared_session = false;
        a.agent_chat.start_test_turn(&a.session, None);
        let turn0 = a.agent_chat.active_turn().unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        assert!(tab_assistant_busy(&a, 0) && !tab_assistant_busy(&a, 1));

        // Closing the background busy tab sets `closing_busy` without stopping its turn.
        close(&mut a, 0, false);
        assert_eq!(a.docs.closing_busy, Some(0));
        assert_eq!(a.docs.count(), 2);
        let slot0 = a.docs.slot(0).unwrap();
        assert!(slot0.agent_chat.has_active_turn() && !slot0.agent_chat.is_stopped());
        assert!(turn0.load(std::sync::atomic::Ordering::Relaxed));

        // Switching back to the busy tab also prompts on closing the active tab.
        a.docs.closing_busy = None;
        switch(&mut a, 0);
        assert!(tab_assistant_busy(&a, 0));
        close(&mut a, 0, false);
        assert_eq!(a.docs.closing_busy, Some(0));
        assert!(a.agent_chat.has_active_turn() && !a.agent_chat.is_stopped());
        assert!(turn0.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn busy_close_modal_keep_open_escape_enter_and_close_button_leave_tab_and_turn_untouched() {
        crate::i18n::install();
        assert_eq!(solidcraft_ui_text::Locale::for_language("en").text("document.assistant_busy_title"), "Assistant is working on this tab");
        assert_eq!(solidcraft_ui_text::Locale::for_language("fr").text("document.assistant_busy_title"), "L'assistant travaille sur cet onglet");
        assert_eq!(
            solidcraft_ui_text::Locale::for_language("fr").format("document.assistant_busy_detail", &[("name", "Bracket")]),
            "Fermer « Bracket » arrêtera la tâche en cours."
        );
        assert_eq!(solidcraft_ui_text::Locale::for_language("fr").text("document.assistant_busy_keep_open"), "Garder ouvert");
        assert_eq!(solidcraft_ui_text::Locale::for_language("fr").text("document.assistant_busy_stop_and_close"), "Arrêter et fermer");

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.agent_shared_session = true;
        let tab0 = h.app.docs.active_tab();
        h.app.agent_chat.start_test_turn(&h.app.session, Some(tab0));
        let turn_active = h.app.agent_chat.active_turn().unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();

        for dismiss in [
            json!({"click": {"handle": "dialog:Keep open"}}),
            json!({"key": "Escape"}),
            json!({"key": "Enter"}),
            json!({"click": {"handle": "dialog:close"}}),
        ] {
            close(&mut h.app, 0, false);
            assert_eq!(h.app.docs.closing_busy, Some(0), "{dismiss}");
            h.frames(3);
            assert!(crate::scenario::handle_at("dialog:Keep open").is_some(), "{dismiss}");
            assert!(crate::scenario::handle_at("dialog:Stop and close").is_some(), "{dismiss}");
            h.step(&dismiss).unwrap();
            h.frames(2);
            assert!(h.app.docs.closing_busy.is_none(), "{dismiss}");
            assert!(h.app.docs.busy_close_confirmed.is_none(), "{dismiss}");
            assert_eq!(h.app.docs.count(), 2, "{dismiss}");
            assert!(h.app.agent_chat.has_active_turn(), "{dismiss}");
            assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed), "{dismiss}");
            assert!(!h.app.agent_chat.is_stopped(), "{dismiss}");
        }
    }

    #[test]
    fn busy_close_modal_stop_and_close_handles_clean_and_dirty_tabs_and_force_bypasses() {
        // Clean busy tab (shared session): Stop and close closes tab and cancels turn.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.agent_shared_session = true;
        let tab0 = h.app.docs.active_tab();
        h.app.agent_chat.start_test_turn(&h.app.session, Some(tab0));
        let turn_active = h.app.agent_chat.active_turn().unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();

        close(&mut h.app, 0, false);
        assert_eq!(h.app.docs.closing_busy, Some(0));
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:Stop and close"}})).unwrap();
        h.frames(2);
        assert!(h.app.docs.closing_busy.is_none());
        assert!(h.app.docs.closing.is_none());
        assert!(h.app.docs.busy_close_confirmed.is_none());
        assert_eq!(h.app.docs.count(), 1);
        assert!(!turn_active.load(std::sync::atomic::Ordering::Relaxed));

        // Dirty busy tab (per-tab session): Stop and close transitions cleanly to the save prompt.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.agent_shared_session = false;
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        h.app.agent_chat.start_test_turn(&h.app.session, None);
        let turn_active = h.app.agent_chat.active_turn().unwrap();
        open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();

        close(&mut h.app, 0, false);
        assert_eq!(h.app.docs.closing_busy, Some(0));
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:Stop and close"}})).unwrap();
        h.frames(2);
        assert!(h.app.docs.closing_busy.is_none());
        assert_eq!(h.app.docs.closing, Some(0));
        assert_eq!(h.app.docs.count(), 2);
        assert!(crate::scenario::handle_at("dialog:Save").is_some());

        // Cancelling the save prompt clears `busy_close_confirmed` and keeps tab + turn alive.
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.docs.closing.is_none());
        assert!(h.app.docs.busy_close_confirmed.is_none());
        assert_eq!(h.app.docs.count(), 2);
        assert!(turn_active.load(std::sync::atomic::Ordering::Relaxed));

        // Re-closing prompts for busy assistant again, then Don't Save completes the close.
        close(&mut h.app, 0, false);
        assert_eq!(h.app.docs.closing_busy, Some(0));
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:Stop and close"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.docs.closing, Some(0));
        h.step(&json!({"click": {"handle": "dialog:Don't Save"}})).unwrap();
        h.frames(2);
        assert!(h.app.docs.closing.is_none());
        assert!(h.app.docs.closing_busy.is_none());
        assert!(h.app.docs.busy_close_confirmed.is_none());
        assert_eq!(h.app.docs.count(), 1);
        assert!(!turn_active.load(std::sync::atomic::Ordering::Relaxed));

        // `force = true` bypasses `closing_busy` even on a single busy tab.
        let mut a = app();
        a.preferences.agent_shared_session = true;
        let tab0 = a.docs.active_tab();
        a.agent_chat.start_test_turn(&a.session, Some(tab0));
        let turn_active = a.agent_chat.active_turn().unwrap();
        close(&mut a, 0, true);
        assert!(a.docs.closing_busy.is_none());
        assert!(a.docs.busy_close_confirmed.is_none());
        assert!(!turn_active.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn closing_busy_modal_blocks_colliding_tab_and_quit_actions() {
        let mut a = app();
        a.preferences.agent_shared_session = true;
        let tab0 = a.docs.active_tab();
        a.agent_chat.start_test_turn(&a.session, Some(tab0));
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        assert_eq!(a.docs.active, 1);

        close(&mut a, 0, false);
        assert_eq!(a.docs.closing_busy, Some(0));
        assert!(a.docs.save_prompt_busy());

        move_tab(&mut a, 0, 1);
        assert_eq!(a.docs.active, 1);
        cycle(&mut a, true);
        assert_eq!(a.docs.active, 1);
        duplicate(&mut a, 0);
        assert_eq!(a.docs.count(), 2);
        close(&mut a, 1, false);
        assert_eq!(a.docs.closing_busy, Some(0));
        assert_eq!(a.docs.count(), 2);
        request_quit(&mut a);
        assert!(a.docs.quitting.is_none());
    }

    /// The kernel forms a left design lets go of are freed off the window's thread.
    #[test]
    fn a_left_designs_kernel_forms_are_freed_off_the_window_thread() {
        use std::sync::mpsc::{Sender, channel};
        struct Probe(Sender<std::thread::ThreadId>);
        impl Drop for Probe {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }
        let (tx, rx) = channel();
        let probe: solidcraft_kernel::LetGoForm = std::sync::Arc::new(Probe(tx));
        free_forms_off_window(vec![probe]);
        let freed_on = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("freed");
        assert_ne!(freed_on, std::thread::current().id());
    }

    #[test]
    fn background_forms_wait_until_turn_or_sketch_becomes_idle_and_never_release_active_tab() {
        let mut a = app();
        a.home.open = false;
        a.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(a.session.model.state().bodies.iter().all(|b| b.body.holds_kernel_form()));

        // Active tab forms are never released prematurely when retrying idle background tabs.
        open_tab(&mut a, Session::default()).unwrap();
        assert!(!a.docs.slot(0).unwrap().session.model.state().bodies[0].body.holds_kernel_form());
        a.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        assert!(a.session.model.state().bodies[0].body.holds_kernel_form());
        release_idle_background_forms(&mut a);
        assert!(a.session.model.state().bodies[0].body.holds_kernel_form(), "active tab forms must never be released");

        // Leaving tab 1 while a sketch is active does not release its forms; once the sketch
        // exits and the tab is idle, the retry helper releases them.
        a.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert!(a.session.active_sketch.is_some());
        switch(&mut a, 0);
        a.run("solid.box", json!({"length": 6, "width": 6, "height": 6, "corner": [20, 0, 0]})).unwrap();
        assert!(a.docs.slot(1).unwrap().session.model.state().bodies[0].body.holds_kernel_form(), "active sketch keeps forms on switch");
        release_idle_background_forms(&mut a);
        assert!(a.docs.slot(1).unwrap().session.model.state().bodies[0].body.holds_kernel_form(), "retry must not release while sketch is open");
        a.docs.slot_mut(1).unwrap().session.execute("sketch.cancel", &json!({})).unwrap();
        assert!(a.docs.slot(1).unwrap().session.active_sketch.is_none());
        release_idle_background_forms(&mut a);
        assert!(
            a.docs.slot(1).unwrap().session.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()),
            "retry releases forms once background sketch closes"
        );
        assert!(a.session.model.state().bodies.iter().any(|b| b.body.holds_kernel_form()), "active tab 0 keeps its forms");

        // Leaving tab 0 while a shared-session Assistant turn is busy on it keeps its forms
        // until the turn ends.
        a.preferences.agent_shared_session = true;
        let tab0 = a.docs.active_tab();
        a.agent_chat.start_test_turn(&a.session, Some(tab0));
        switch(&mut a, 1);
        a.run("solid.box", json!({"length": 7, "width": 7, "height": 7, "corner": [40, 0, 0]})).unwrap();
        assert!(a.agent_chat.is_busy_on_tab(tab0));
        assert!(
            a.docs.slot(0).unwrap().session.model.state().bodies.iter().any(|b| b.body.holds_kernel_form()),
            "busy shared turn keeps forms on switch"
        );
        release_idle_background_forms(&mut a);
        assert!(
            a.docs.slot(0).unwrap().session.model.state().bodies.iter().any(|b| b.body.holds_kernel_form()),
            "retry must not release while shared turn is busy"
        );
        crate::agent_chat::disconnect(&mut a);
        assert!(!a.agent_chat.is_busy_on_tab(tab0));
        assert!(
            a.docs.slot(0).unwrap().session.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()),
            "finishing shared turn retries release for idle background tab"
        );
        assert!(a.session.model.state().bodies.iter().any(|b| b.body.holds_kernel_form()), "active tab 1 keeps its forms");
    }

    use std::sync::mpsc::{Receiver, Sender, channel};

    /// Where, and after what, a probed design was freed.
    struct FreedAt {
        thread: std::thread::ThreadId,
        stopped: bool,
        autosave_files: usize,
    }

    /// Rides in a session's `open_stale` hook, which is freed after its model: it reports how the
    /// design is freed and can hold the free until released.
    struct FreeProbe {
        stopped: Box<dyn Fn() -> bool + Send + Sync>,
        autosave_dir: Option<std::path::PathBuf>,
        seen: Sender<FreedAt>,
        release: std::sync::Mutex<Receiver<()>>,
        done: Sender<()>,
    }

    impl Drop for FreeProbe {
        fn drop(&mut self) {
            let autosave_files = self.autosave_dir.as_ref().map_or(0, |dir| std::fs::read_dir(dir).map_or(0, Iterator::count));
            let _ = self.seen.send(FreedAt { thread: std::thread::current().id(), stopped: (self.stopped)(), autosave_files });
            let _ = self.release.lock().unwrap_or_else(std::sync::PoisonError::into_inner).recv_timeout(std::time::Duration::from_secs(10));
            let _ = self.done.send(());
        }
    }

    /// The ends of a [`FreeProbe`] a test keeps: it is released by `release`, unless not `held`.
    struct Freeing {
        seen: Receiver<FreedAt>,
        release: Sender<()>,
        done: Receiver<()>,
    }

    fn probe_free(session: &mut Session, autosave_dir: Option<std::path::PathBuf>, held: bool) -> Freeing {
        fn keep(_: &FreeProbe) {}
        let (seen, seen_rx) = channel();
        let (release_tx, release_rx) = channel();
        let (done, done_rx) = channel();
        if !held {
            release_tx.send(()).unwrap();
        }
        let token = session.stop_token();
        let probe = FreeProbe { stopped: Box::new(move || token.is_stopped()), autosave_dir, seen, release: std::sync::Mutex::new(release_rx), done };
        session.open_stale = Some(Box::new(move |_| keep(&probe)));
        Freeing { seen: seen_rx, release: release_tx, done: done_rx }
    }

    /// A closed tab's design is freed off the window's thread, once its autosave is discarded and
    /// its work stopped, and closing does not wait for it.
    #[test]
    fn a_closed_tab_is_freed_off_the_window_thread_after_its_autosave_and_work_are_let_go() {
        let timeout = std::time::Duration::from_secs(10);
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-close-free-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = app();
        let mut closing = solidcraft_engine_app::session();
        closing.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let held = probe_free(&mut closing, Some(dir.clone()), true);
        let mut saver = solidcraft_engine::recovery::Autosaver::new(&dir, std::time::Duration::from_secs(3600)).unwrap();
        assert!(saver.save(&closing).unwrap());
        open_tab(&mut a, closing).unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        a.docs.slot_mut(1).unwrap().autosave = Some(saver);
        close(&mut a, 1, true);
        let freed = held.seen.recv_timeout(timeout).expect("the design is freed");
        assert_ne!(freed.thread, std::thread::current().id());
        assert!((freed.stopped, freed.autosave_files) == (true, 0), "stopped and discarded first");
        assert!(held.done.try_recv().is_err(), "closing did not wait for the free");
        held.release.send(()).unwrap();
        held.done.recv_timeout(timeout).expect("freed once released");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What the window still holds of a closed design (its caches let go a few frames later) is
    /// not freed by the window: the thread holds the model state until the window has let go, and
    /// is the one to free it.
    #[test]
    fn the_thread_holds_the_state_until_the_window_lets_go_and_frees_it() {
        let mut a = app();
        let mut closing = solidcraft_engine_app::session();
        closing.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let freeing = probe_free(&mut closing, None, false);
        let window_holds = closing.model.state();
        let gone = std::sync::Arc::downgrade(&window_holds);
        open_tab(&mut a, closing).unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        let before = std::sync::Arc::strong_count(&window_holds);
        close(&mut a, 1, true);
        freeing.done.recv_timeout(std::time::Duration::from_secs(10)).expect("the design is freed");
        assert_eq!(std::sync::Arc::strong_count(&window_holds), before, "the session's hold went, the thread's came");
        // The window lets go: it only decrements, and the thread frees the state.
        drop(window_holds);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while gone.upgrade().is_some() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(gone.upgrade().is_none(), "freed once the window let go");
    }

    /// The same for where an assembly's parts are placed, which is another state than its model.
    #[test]
    fn the_thread_holds_an_assemblys_placed_bodies_until_the_window_lets_go() {
        let mut a = app();
        let mut closing = solidcraft_engine_app::session();
        closing.execute("component.create", &json!({"name": "Part"})).unwrap();
        closing.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let window_holds = closing.world_state().unwrap();
        assert!(!std::sync::Arc::ptr_eq(&window_holds, &closing.model.state()), "placed");
        let gone = std::sync::Arc::downgrade(&window_holds);
        let freeing = probe_free(&mut closing, None, false);
        open_tab(&mut a, closing).unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        close(&mut a, 1, true);
        freeing.done.recv_timeout(std::time::Duration::from_secs(10)).expect("the design is freed");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(std::sync::Arc::strong_count(&window_holds) > 1, "the thread holds it too");
        drop(window_holds);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while gone.upgrade().is_some() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(gone.upgrade().is_none(), "freed once the window let go");
    }

    /// Where no thread starts, the closed design is freed where it was.
    #[test]
    fn a_closed_tab_is_freed_in_place_when_no_thread_starts() {
        let mut a = app();
        let mut closing = solidcraft_engine_app::session();
        let freeing = probe_free(&mut closing, None, false);
        open_tab(&mut a, closing).unwrap();
        open_tab(&mut a, solidcraft_engine_app::session()).unwrap();
        crate::worker::refused(|| close(&mut a, 1, true));
        let freed = freeing.seen.try_recv().expect("freed before close returned");
        assert!(freed.thread == std::thread::current().id() && freed.stopped);
    }

    /// Bench: `close` and the frame after it, on a tab of a part with a long history or of an
    /// assembly, shown or behind, the design freed in place (as before) or off the window's thread.
    /// `cargo test -p solidcraft-ui-egui --lib --profile profiling closing_a_big_tab_bench -- --ignored --nocapture`
    #[test]
    #[ignore = "bench: prints the time close and the next frame take, freed in place and off the window thread"]
    fn closing_a_big_tab_bench() {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let big = |assembly: bool| {
            let mut s = solidcraft_engine_app::session();
            if !assembly {
                s.execute("solid.box", &json!({"length": 420, "width": 420, "height": 10})).unwrap();
            }
            for i in 0..300 {
                let (x, y) = (f64::from(i % 20) * 20.0, f64::from(i / 20) * 20.0);
                let (command, params) = if assembly {
                    ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, y, 0]}))
                } else {
                    ("solid.hole", json!({"position": [x + 10.0, y + 10.0, 10], "diameter": 6}))
                };
                s.execute(command, &params).unwrap();
            }
            s.model.state().bodies.iter().for_each(|b| drop(b.mesh()));
            s
        };
        for round in 0..3 {
            for (assembly, shown) in [(false, true), (false, false), (true, true), (true, false)] {
                for in_place in if round % 2 == 0 { [true, false] } else { [false, true] } {
                    let mut h = design_open();
                    h.app.session = big(assembly);
                    let undo = h.app.session.undo.len();
                    let freeing = probe_free(&mut h.app.session, None, false);
                    open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
                    if shown {
                        switch(&mut h.app, 0);
                    }
                    h.frames(2);
                    let started = std::time::Instant::now();
                    if in_place {
                        crate::worker::refused(|| close(&mut h.app, 0, true));
                    } else {
                        close(&mut h.app, 0, true);
                    }
                    let closed = started.elapsed();
                    h.frames(1);
                    let framed = started.elapsed();
                    freeing.done.recv_timeout(std::time::Duration::from_secs(120)).unwrap();
                    println!(
                        "closing_a_big_tab round={round} {} undo={undo} {} {} close_ms={:.1} close_and_frame_ms={:.1}",
                        if assembly { "assembly" } else { "part" },
                        if shown { "shown" } else { "behind" },
                        if in_place { "in_place" } else { "off_thread" },
                        ms(closed),
                        ms(framed)
                    );
                }
            }
        }
    }
}
