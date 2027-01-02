//! The browser (left): the design as a tree of components, each with its bodies, sketches and
//! construction planes, plus document settings and the origin.
//!
//! Rows are drawn in code (icons from [`icons`]) and act through commands. A click selects
//! (Ctrl adds, Shift extends over the visible rows), a slower second click on a name starts
//! renaming it, hovering a body row lights it up in the viewport, a double-click on a sketch
//! edits it, and a right-click opens the item's menu ([`crate::context_menu`]).

use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_engine::geom::prelude::*;

#[path = "browser_cache.rs"]
mod cache;
#[cfg(test)]
#[path = "occurrence_ui_tests.rs"]
mod occurrence_ui_tests;

#[cfg(test)]
#[path = "occurrence_gizmo_tests.rs"]
mod occurrence_gizmo_tests;

#[path = "browser_model.rs"]
mod model;

mod features;
mod placement_order;
mod point_clouds;
pub use point_clouds::CloudPanel;
pub(crate) use point_clouds::point_cloud_tracks;

/// Offer the order if any one list in this assembly can change.
pub(crate) fn placement_order(app: &SolveApp, path: &[u64]) -> Option<solidcraft_engine::doc::placement_order::Order> {
    let cache = app.tree.cache.as_ref()?;
    let node = if path.is_empty() { &cache.root } else { cache.occurrences.get(path)? };
    let order = app.session.visibility.placement_orders.get(path);
    (order != solidcraft_engine::doc::placement_order::Order::Manual || placement_order::sortable(&node.component_rows)).then_some(order)
}

/// Find for a feature shows the whole tree, so it ends a search (#1413).
pub(crate) fn reveal_feature(app: &mut SolveApp, id: u64, body: &str) {
    app.tree.search.clear();
    features::reveal(app, id, body);
}

/// Whether folders start open: unless Preferences › Layout › Browser rows start closed is on,
/// when they, and placements whatever "Components start open" says ([`placement_open`]), open
/// with their arrow, Find in Browser or Expand All (#8768). The design's own row always starts
/// open.
pub(crate) fn rows_start_open(app: &SolveApp) -> bool {
    !app.preferences.browser_rows_start_closed
}

/// Whether the Browser follows the 3D view: a body or placement picked there opens the Browser
/// down to its row (#3005), and the rows above what is selected or under the pointer are marked
/// (#3009). It always does: "Browser rows start closed" only decides how rows are first drawn,
/// and no longer stops picks from revealing their row (#25420). `browser_open_to_pick` off keeps
/// the marks and leaves the rows ([`reveal_pick`]).
fn follows_view(_app: &SolveApp) -> bool {
    true
}

/// Whether the Browser tree panel is open now. The panel layout holds the effective state (a
/// panel closed from its host menu keeps its instance with `requested_open` false), and the
/// window's flag is the fallback for a layout that has no Browser instance yet.
pub(crate) fn panel_open(app: &SolveApp) -> bool {
    app.panel_runtime()
        .and_then(|runtime| runtime.layout().layout().instances.iter().find(|panel| panel.id.0 == "browser").map(|panel| panel.requested_open))
        .unwrap_or(app.ui.show_browser)
}

/// Reveal a production panel and its tab so an explicit Find can reach the real rows.
pub(crate) fn reveal_shared_panel(app: &mut SolveApp, name: &str) {
    use solidcraft_engine::panels::{LayoutAction, Mutation};

    let Some(layout) = app.panel_runtime().map(|runtime| runtime.layout().layout()) else { return };
    let Some(panel) = layout.instances.iter().find(|panel| panel.id.0 == name) else { return };
    let id = panel.id.clone();
    if !panel.requested_open {
        let mutation = Mutation::Open { kind: panel.kind.clone(), instance: id.clone(), destination: None };
        if app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![mutation] }).is_err() {
            return;
        }
    }
    let Some(section) = app.panel_runtime().and_then(|runtime| runtime.layout().layout().containing(&id).ok()) else { return };
    let mut mutations = Vec::new();
    if section.collapsed {
        mutations.push(Mutation::Collapse { section: section.id.clone(), collapsed: false });
    }
    if section.active != id {
        mutations.push(Mutation::Activate { instance: id });
    }
    if !mutations.is_empty() {
        let _ = app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations });
    }
}

/// Close a production panel in the layout, so the panel state follows the window's flag (#16058).
/// A layout without that panel keeps the flag alone.
pub(crate) fn close_shared_panel(app: &mut SolveApp, name: &str) {
    use solidcraft_engine::panels::{LayoutAction, Mutation};

    let Some(layout) = app.panel_runtime().map(|runtime| runtime.layout().layout()) else { return };
    let Some(panel) = layout.instances.iter().find(|panel| panel.id.0 == name) else { return };
    if !panel.requested_open {
        return;
    }
    let mutation = Mutation::Close { instance: panel.id.clone() };
    if app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![mutation] }).is_ok() {
        app.tree.content.panel_closed(name);
    }
}

/// Find in Browser for a body: show the Browser and find the body there ([`find_in_tree`]). It
/// shows the whole tree, so it ends a search; a pick in the view keeps one ([`reveal_pick`], #1413).
pub(crate) fn reveal_body(app: &mut SolveApp, body: &str) {
    sync_reveals(app);
    app.tree.search.clear();
    app.ui.show_browser = true;
    reveal_shared_panel(app, "browser");
    find_in_tree(app, body);
}

/// Find in Browser for a component placement: show the Browser and open the rows down to it.
pub(crate) fn reveal_occurrence(app: &mut SolveApp, path: &[u64]) {
    sync_reveals(app);
    app.tree.search.clear();
    app.ui.show_browser = true;
    reveal_shared_panel(app, "browser");
    find_occurrence_in_tree(app, path);
}

/// Find in Browser for a sketch: show the Browser and open the rows down to its Sketches folder.
pub(crate) fn reveal_sketch(app: &mut SolveApp, id: u64) {
    sync_reveals(app);
    app.tree.search.clear();
    if app.preferences.history_in_browser {
        reveal_in_history(app, id);
        return;
    }
    let Some(component) = app.session.doc.feature(id).map(|f| f.component) else { return };
    let path = if component == 0 {
        Vec::new()
    } else {
        app.session
            .active_occurrence_path
            .clone()
            .filter(|_| app.session.active_component == component)
            .unwrap_or_else(|| app.session.doc.first_path(component))
    };
    app.ui.show_browser = true;
    reveal_shared_panel(app, "browser");
    app.tree.reveal = None;
    app.tree.reveal_source = None;
    app.tree.reveal_occurrence = None;
    app.tree.reveal_construction = None;
    app.tree.reveal_feature = None;
    app.tree.found = None;
    open_found_item_rows(app, component, &path, "sketches", &id.to_string());
}

/// Show the Browser and open the Joints folder that lists joint `id`: the design's own, or the
/// one of the subassembly that holds both its parts, with the placements above it.
pub(crate) fn reveal_joint(app: &mut SolveApp, id: u64) {
    let doc = app.session.doc.clone();
    let path = doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.owner_path(&doc)).unwrap_or_default();
    reveal_joints(app);
    if path.is_empty() {
        return;
    }
    open_placements(app, &path);
    set_open(app, &format!("{}/own-joints", occurrence_key(&path)), true, true);
}

/// Open the rows of the placements down to the one at `path`, itself included, and the groups they are in.
pub(crate) fn open_placements(app: &mut SolveApp, path: &[u64]) {
    let mut groups = Vec::new();
    open_component_group_ancestors(app, path, rows_start_open(app), &mut groups);
    for (key, start_open) in groups {
        set_open(app, &key, start_open, true);
    }
    for depth in 1..=path.len() {
        set_open(app, &occurrence_key(&path[..depth]), true, true);
    }
}

/// Show the Browser and open the root Joints folder.
pub(crate) fn reveal_joints(app: &mut SolveApp) {
    sync_reveals(app);
    app.tree.search.clear();
    app.ui.show_browser = true;
    reveal_shared_panel(app, "browser");
    set_open(app, "c0", true, true);
    set_open(app, "c0/joints", true, true);
}

/// What the last Find in Browser found.
struct Found {
    /// The body, by its name in the world.
    body: String,
    /// The placement it is in (empty for a body of the design itself).
    path: Vec<u64>,
    /// The selection the find left: the path lights the rows above the body until it changes.
    selection: Vec<Sel>,
}

/// Whether a row keyed by `key` starts open under the current preferences.
fn row_starts_open(app: &SolveApp, key: &str) -> bool {
    if key == "c0" {
        true
    } else if is_placement_key(key) {
        app.preferences.browser_components_open && rows_start_open(app)
    } else {
        rows_start_open(app)
    }
}

/// Open `rows` and close any rows that the previous reveal auto-opened (unless they are also in
/// `rows`, were toggled by hand since, or now start open by preference).
fn open_found_rows(app: &mut SolveApp, rows: Vec<(String, bool)>) {
    let mut opened = Vec::new();
    for (key, was_collapsed) in std::mem::take(&mut app.tree.found_rows) {
        if row_starts_open(app, &key) {
            continue;
        }
        if rows.iter().any(|(row, _)| *row == key) {
            opened.push((key, was_collapsed));
        } else {
            app.tree.expanded.remove(&key);
            if was_collapsed {
                app.tree.collapsed.insert(key);
            }
        }
    }
    for (key, default) in rows {
        let was_collapsed = app.tree.collapsed.contains(&key);
        if set_open(app, &key, default, true) && !default && !opened.iter().any(|(row, _)| *row == key) {
            opened.push((key, was_collapsed));
        }
    }
    app.tree.found_rows = opened;
}

fn open_component_group_ancestors(app: &SolveApp, path: &[u64], start_open: bool, rows: &mut Vec<(String, bool)>) {
    for (depth, &occ_id) in path.iter().enumerate() {
        let Some(parent_comp) = app.session.doc.occurrences.iter().find(|o| o.id == occ_id).map(|o| o.parent) else { continue };
        let Some(parent_path) = path.get(..depth) else { continue };
        let scope = if parent_path.is_empty() { "c0".to_string() } else { occurrence_key(parent_path) };
        rows.extend(group_chain(app, parent_comp, "components", &occ_id.to_string()).into_iter().map(|id| (format!("{scope}/g{id}"), start_open)));
    }
}

/// Open the rows down to an item of `folder` (keyed `key` there) in the placement at `path` of
/// `component`: the design, the placements, the folder and the groups around the item. Rows that
/// started closed and were opened by the last find close again unless they are on this path or
/// were toggled by hand since.
fn open_found_item_rows(app: &mut SolveApp, component: u64, path: &[u64], folder: &str, key: &str) {
    let start_open = rows_start_open(app);
    let placement_start_open = app.preferences.browser_components_open && start_open;
    // An item of the design itself is in no placement: its folder is the design's (`c0`).
    let scope = if path.is_empty() { format!("c{component}") } else { occurrence_key(path) };
    let mut rows = vec![("c0".to_string(), true)];
    open_component_group_ancestors(app, path, start_open, &mut rows);
    rows.extend((1..=path.len()).map(|depth| (occurrence_key(&path[..depth]), placement_start_open)));
    rows.push((format!("{scope}/{folder}"), start_open));
    rows.extend(group_chain(app, component, folder, key).into_iter().map(|id| (format!("{scope}/g{id}"), start_open)));
    open_found_rows(app, rows);
}

/// Open the rows that hold a body and no others: the document, the placements down to it, its
/// Bodies folder and any group around it. Rows that started closed and were opened by the last
/// find close again, unless they were opened or closed by hand since or are on this path. The
/// body's row is scrolled into view, and the path lights the rows leading to it. The path is
/// looked up once, here: the rows are opened before drawing, because a closed row never draws
/// what is inside it.
fn find_in_tree(app: &mut SolveApp, body: &str) {
    app.tree.reveal_feature = None;
    app.tree.reveal_occurrence = None;
    app.tree.reveal_construction = None;
    app.tree.reveal = Some(body.to_string());
    remember_reveal_source(app, body);
    let Some((component, source, path)) = body_placement(app, body) else { return };
    open_found_item_rows(app, component, &path, "bodies", &source);
    app.tree.found = Some(Found { body: body.to_string(), path, selection: app.session.selection.clone() });
}

/// Find in Browser for a construction plane, axis or point (#15355): select it, show the Browser
/// and open the rows down to its row in its component's Construction folder (in the component's
/// first placement), as [`reveal_body`] does for a body.
pub(crate) fn reveal_construction(app: &mut SolveApp, id: u64) {
    sync_reveals(app);
    let Some(f) = app.session.doc.feature(id) else { return };
    if !f.kind.is_construction() {
        return;
    }
    let (component, sel) = (f.component, solidcraft_engine::browser_find::construction_sel(f));
    let _ = app.run("select.set", json!({ "items": [sel] }));
    // With the Construction folder hidden ("Hide the Construction folder"), the History lists it:
    // in the Browser, or in its own panel, as Find in History goes.
    if folder_hidden_by_preference(app, "construction") {
        app.tree.reveal_construction = None;
        if app.preferences.history_in_browser {
            reveal_in_history(app, id);
        } else {
            app.ui.show_timeline = true;
            crate::timeline_left::reveal_feature(app, id);
            request_timeline_reveal(app, id);
            reveal_shared_panel(app, "history");
        }
        return;
    }
    app.ui.show_browser = true;
    reveal_shared_panel(app, "browser");
    app.tree.reveal = None;
    app.tree.reveal_source = None;
    app.tree.reveal_occurrence = None;
    app.tree.reveal_feature = None;
    app.tree.found = None;
    app.tree.reveal_construction = Some(id);
    // The design's own construction is in no placement; a component's is under its first one.
    let path = if component == 0 {
        Vec::new()
    } else {
        match app.session.doc.placements().into_iter().find(|(owner, _, _)| *owner == component) {
            Some((_, path, _)) => path,
            None => return,
        }
    };
    open_found_item_rows(app, component, &path, "construction", &id.to_string());
}

/// Open the rows above a component placement and no others: the document and each ancestor
/// placement down to its parent, leaving the placement itself and its Bodies folder as they were.
/// Rows that started closed and were opened by the previous reveal close again unless toggled by
/// hand since or needed by this path.
fn find_occurrence_in_tree(app: &mut SolveApp, path: &[u64]) {
    if path.is_empty() || app.session.doc.placement_frame(path).is_err() {
        return;
    }
    app.tree.reveal = None;
    app.tree.reveal_source = None;
    app.tree.reveal_feature = None;
    app.tree.reveal_construction = None;
    app.tree.found = None;
    app.tree.reveal_occurrence = Some(path.to_vec());
    let start_open = rows_start_open(app);
    let placement_start_open = app.preferences.browser_components_open && start_open;
    let mut rows = vec![("c0".to_string(), true)];
    open_component_group_ancestors(app, path, start_open, &mut rows);
    rows.extend((1..path.len()).map(|depth| (occurrence_key(&path[..depth]), placement_start_open)));
    open_found_rows(app, rows);
}

/// Another design is shown: the rows the last Find in Browser opened were that design's, and the
/// next Find leaves this one's rows as they are.
pub(crate) fn forget_found(app: &mut SolveApp) {
    app.tree.found_rows.clear();
    app.tree.found = None;
}

/// The design the tree was last read from is let go of: the tree reads the one shown again.
pub(crate) fn forget_model(app: &mut SolveApp) {
    app.tree.model = None;
}

/// The placement a body (by its world name) is in: its component, its name in that component and
/// the placement's path. One look through the placements.
fn body_placement(app: &SolveApp, body: &str) -> Option<(u64, String, Vec<u64>)> {
    let source = crate::open_meshing::session_world(&app.session).body(body).map(|selected| selected.definition_name().to_string())?;
    let component = app.session.model.state().body(&source).map(|definition| definition.component)?;
    let path = placement_named(app, &source, component, body)?;
    Some((component, source, path))
}

/// The path of the placement of `component` in which its body `source` has the world name
/// `body`. Every component's first placement keeps the definition's name, so the owner must
/// match too. The design is indexed once for the look, so a component placed many times costs
/// its placements, not its placements times the design.
pub(crate) fn placement_named(app: &SolveApp, source: &str, component: u64, body: &str) -> Option<Vec<u64>> {
    let state = app.session.model.state();
    let doc = &app.session.doc;
    let names = solidcraft_engine::doc::WorldNames::new(doc, &state);
    doc.placements().into_iter().find(|(owner, path, _)| *owner == component && names.name(source, component, path) == body).map(|(_, path, _)| path)
}

pub(crate) fn reveal_in_history(app: &mut SolveApp, id: u64) {
    app.tree.search.clear();
    features::reveal_in_history(app, id);
}

#[cfg(test)]
#[path = "browser_model_tests.rs"]
mod model_tests;

#[cfg(test)]
#[path = "browser_change_perf_tests.rs"]
mod change_perf_tests;

use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

use egui::{Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{BrowserEntry, Document, FeatureKind};

use crate::browser_search::Placed;
use crate::context_menu::{Target, isolate_bodies_item};
use crate::ui_kit::Item;
use solidcraft_theme::Tokens;

use crate::SolveApp;

/// The Browser's rows on screen: (label, row rect, fold arrow area, open).
/// Other presentations expose their geometry through `semantic_content::output`.
pub fn drawn_rows() -> Vec<crate::semantic_content::DrawnRow> {
    use crate::semantic_content::{ContentOwner, output};
    output(ContentOwner::BROWSER).rows
}

pub fn drawn_occurrences() -> Vec<crate::semantic_content::DrawnOccurrence> {
    crate::semantic_content::output(crate::semantic_content::ContentOwner::BROWSER).occurrences
}

/// Browser state kept between frames.
#[derive(Default)]
pub struct TreeState {
    /// Geometry and assembly queries, independent of the camera, selection and row visibility.
    model: Option<model::Model>,
    /// Rows closed by the user (keys like `c0/bodies`): read for rows that start open.
    pub collapsed: BTreeSet<String>,
    /// Rows opened by the user: read for rows that start closed. A row opened or closed by hand
    /// is written to both sets ([`set_open`]), so it keeps its state whichever way it starts.
    pub expanded: BTreeSet<String>,
    /// The weld selected in the Welds folder: its row clicked, or its bead clicked in the view.
    /// Set it with [`select_weld`] (which notes the design it is of); it is the selected thing
    /// only while nothing else is ([`selected_weld`]).
    pub selected_weld: Option<u64>,
    /// The design the selected weld is of (its session's `uid`): the Browser's state is shared
    /// by the open designs, whose welds are numbered alike.
    selected_weld_in: u64,
    /// The welds picked with it by Ctrl and Shift clicks (W87), `selected_weld` among them; they
    /// count only while it does ([`selected_welds`]).
    picked_welds: Vec<u64>,
    /// The welds were picked by a symbol (in the view or its row), not by a bead: V takes the symbols.
    pub(crate) weld_symbol_picked: bool,
    /// The weld whose symbol's row is under the pointer this frame: its beads are lit, as a weld
    /// row's are ([`hover_weld`]).
    hovered_weld: Option<u64>,
    /// What the weld folders of `weld_kind_folders` are grouped by, where that is not type and size (W64): a view, not saved.
    pub(crate) weld_groups_by: std::collections::BTreeMap<String, WeldGroupsBy>,
    /// The weld folders (`welds`, `weld_symbols`) listed grouped by weld type and size instead of
    /// by the user's groups (W41): a view, not saved.
    pub(crate) weld_kind_folders: BTreeSet<String>,
    /// The Welds folder lists the welds by status instead ([`welds_by_status`]): a view, not saved.
    pub(crate) welds_by_status: bool,
    /// Scroll to this body's row (by the name it has in the world, which tells the placements
    /// of a part apart): Find in Browser, and a body picked in the viewport while the Browser
    /// follows the 3D view (#3005). [`find_in_tree`] opens the rows above it.
    pub reveal: Option<String>,
    /// Enough provenance to distinguish temporary rollback/suppression from target removal.
    reveal_source: Option<BodyRevealSource>,
    /// Scroll to this component placement's row (its path of occurrence ids): a component picked
    /// in the viewport while the Browser follows the 3D view. [`find_occurrence_in_tree`] opens
    /// only its ancestor placements.
    pub reveal_occurrence: Option<Vec<u64>>,
    /// Runtime owner of the active pending requests, including requests with numeric IDs.
    reveal_session: Option<u64>,
    /// The rows the last reveal auto-opened `(key, was_collapsed)`, for the next one to close
    /// again. A row opened or closed by hand since leaves the list.
    found_rows: Vec<(String, bool)>,
    /// What the last Find in Browser found, until the selection changes.
    found: Option<Found>,
    /// A native feature to reveal in its placed component's Features folder (Find in Timeline).
    pub(super) reveal_feature: Option<features::Reveal>,
    /// The search above the tree (#1413).
    pub search: crate::browser_search::BrowserSearch,
    /// Scroll to this construction plane's, axis's or point's row (its feature id): Find in
    /// Browser on one in the 3D view (#15355). [`reveal_construction`] opens the rows above it.
    reveal_construction: Option<u64>,
    /// The Redefine Sketch Plane panel (sketch id).
    pub redefine: Option<u64>,
    pub redefine_draft: Option<crate::sketch_attachment_ui::Draft>,
    /// What the rows of linked components show about their files.
    pub(crate) links: crate::browser_links::LinkBadges,
    /// Components picked in the tree (they have no viewport selection).
    pub picked_components: Vec<u64>,
    /// The last folder label clicked, for V; independent of the geometry selection.
    picked_folder: Option<FolderPick>,
    /// The saved view, named selection or saved section whose row was clicked last, for F2; it
    /// lasts as a folder pick does.
    picked_named: Option<crate::context_menu::RenameWhat>,
    /// Canvases picked in the tree.
    pub picked_canvases: Vec<ObjectId>,
    /// The placement path of the subassembly being edited in place when the Joints row was last
    /// drawn: its own Joints row starts open while it is ([`crate::dialogs_assembly::assembly_joints`]).
    pub edited_assembly: Option<Vec<u64>>,
    /// Joints picked in the tree (a hidden one shows highlighted while it is picked).
    pub picked_joints: Vec<u64>,
    /// Motion links picked in the tree, as `joint.list` numbers them (#6825).
    pub picked_links: Vec<usize>,
    /// The section whose Analysis row was clicked last, in the session of that uid
    /// (`section_look_at`).
    pub(crate) picked_section: Option<(u64, crate::section_look_at::Section)>,
    /// Folders picked in the feature history (features use the engine selection).
    pub picked_timeline_groups: Vec<solidcraft_engine::doc::ids::ObjectId>,
    /// Last feature-history item clicked, for Shift ranges (`f:<id>` or `g:<id>`).
    pub timeline_anchor: Option<String>,
    /// Which part of the design the History bar shows (`timeline_scope`).
    pub(crate) timeline_scope: crate::timeline_scope::Scope,
    /// The component edited or picked when the History bar last followed it, once it has
    /// (`timeline_scope`).
    pub(crate) timeline_followed: Option<Option<u64>>,
    /// A feature the History bar scrolls into view the next time it draws its items, in the
    /// bottom strip or in the history on the left: the edited component's last, or the one Find
    /// in Timeline found (#5850).
    pub timeline_reveal: Option<u64>,
    /// The feature last open for editing (or its sketch), kept after its window closes so the
    /// History still shows where it was.
    pub last_edited: Option<(u64, u64)>,
    /// Show components marked out of the History bar anyway (#10393). Held by the session; the
    /// History controls' menu carries the switch.
    pub history_show_hidden: bool,
    /// Which features changed which bodies, for the History bar to list a cut on every part it
    /// changed (#25288). Filled when that list is drawn.
    pub(crate) touch: std::sync::Mutex<crate::timeline_scope::TouchCache>,
    /// The runs and folders opened and folded in the active design's History (`history_folds`).
    pub(crate) history_folds: crate::history_folds::Folds,
    /// Those of designs with a file, by file, kept between runs (`history_folds`).
    pub(crate) history_remembered: crate::history_folds::Remembered,
    /// The feature of the face or edge last picked in the view, so a new pick scrolls the
    /// history to it once.
    pub view_pick: Option<u64>,
    /// The sketch open when its curves, points or constraints now picked were picked, with those
    /// picks: they name no sketch, so the History lights that sketch only while it is the open one.
    pub(crate) open_sketch_pick: Option<(u64, Vec<solidcraft_engine::Sel>)>,
    /// The Edit Canvas / Calibrate panel.
    pub canvas_panel: Option<CanvasPanel>,
    /// The Edit Point Cloud panel.
    pub cloud_panel: Option<CloudPanel>,
    /// What the Section Analysis dialog's OK made, per plane of the section, for Edit to start from.
    pub section_dialog: Vec<crate::dialogs::SectionDraft>,
    /// What waits for the Capture Position question: a command id, or [`SAVE`].
    pub capture_prompt: Option<String>,
    /// The design, undo history and visibility when the button last went down: a drag over the eyes
    /// merges the steps it made into one (`eye_drag_frame`).
    eye_press: Option<(u64, Arc<Document>, crate::undo_merge::GestureStart, solidcraft_engine::Visibility)>,
    pub(crate) content: crate::semantic_content::Frame,
    cache: Option<cache::Cache>,
    /// The tree key of each item row the panel has seen, by its id: a Shift range comes back as ids.
    node_keys: std::collections::HashMap<NodeId, String>,
    /// The session, active component and active placement the Browser last saw, so "Fold other
    /// components on activate" folds once per change ([`fold_other_components`]).
    seen_active: Option<(u64, u64, Option<Vec<u64>>)>,
}

struct FolderPick {
    key: String,
    session: u64,
    doc: Weak<Document>,
}

struct BodyRevealSource {
    body: String,
    session: u64,
    creator: u64,
}

/// What is picked in the browser (parts, canvases, joints, motion links, a section, timeline
/// folders), the timeline's Shift-click range start and the open Edit Point Cloud card, parked with
/// their design in its tab slot while another design is shown (#6990). They name things by numbers
/// every design reuses, so another design must never see them; and a design shown only to draw its
/// view window gives them back as they were.
#[derive(Default)]
pub(crate) struct BrowserPicks {
    session: Option<u64>,
    components: Vec<u64>,
    canvases: Vec<ObjectId>,
    joints: Vec<u64>,
    links: Vec<usize>,
    section: Option<(u64, crate::section_look_at::Section)>,
    timeline_groups: Vec<ObjectId>,
    timeline_anchor: Option<String>,
    cloud_panel: Option<CloudPanel>,
}

/// The picks of the design shown until now, leaving none.
pub(crate) fn take_picks(app: &mut SolveApp) -> BrowserPicks {
    let t = &mut app.tree;
    BrowserPicks {
        session: Some(app.session.uid),
        components: std::mem::take(&mut t.picked_components),
        canvases: std::mem::take(&mut t.picked_canvases),
        joints: std::mem::take(&mut t.picked_joints),
        links: std::mem::take(&mut t.picked_links),
        section: t.picked_section.take(),
        timeline_groups: std::mem::take(&mut t.picked_timeline_groups),
        timeline_anchor: t.timeline_anchor.take(),
        cloud_panel: t.cloud_panel.take(),
    }
}

/// Lets go of the canvases, joints, motion links, section and History folders picked. They are no
/// part of the selection, so a click that replaces the selection calls this too: Delete then takes
/// what was clicked last, and only that. A picked component is left to the caller: the History bar follows it.
pub(crate) fn let_go_of_picks(app: &mut SolveApp) {
    let t = &mut app.tree;
    t.picked_canvases.clear();
    t.picked_joints.clear();
    t.picked_links.clear();
    t.picked_section = None;
    t.picked_timeline_groups.clear();
}

/// Puts back the picks parked with the design now shown; picks parked with another session (the
/// slot's design was replaced meanwhile) are dropped.
pub(crate) fn restore_picks(app: &mut SolveApp, picks: BrowserPicks) {
    if picks.session != Some(app.session.uid) {
        return;
    }
    let t = &mut app.tree;
    t.picked_components = picks.components;
    t.picked_canvases = picks.canvases;
    t.picked_joints = picks.joints;
    t.picked_links = picks.links;
    t.picked_section = picks.section;
    t.picked_timeline_groups = picks.timeline_groups;
    t.timeline_anchor = picks.timeline_anchor;
    t.cloud_panel = picks.cloud_panel;
}

/// Pending presentation requests parked alongside their session in a bounded document slot.
/// Pointer input (`view_pick`) deliberately never travels with the slot.
#[derive(Default)]
pub(crate) struct PendingReveals {
    session: Option<u64>,
    body: Option<String>,
    construction: Option<u64>,
    source: Option<BodyRevealSource>,
    occurrence: Option<Vec<u64>>,
    feature: Option<features::Reveal>,
    timeline: Option<u64>,
}

pub(crate) fn discard_reveals(app: &mut SolveApp) {
    app.tree.reveal = None;
    app.tree.reveal_source = None;
    app.tree.reveal_occurrence = None;
    app.tree.reveal_feature = None;
    app.tree.reveal_construction = None;
    app.tree.timeline_reveal = None;
    app.tree.view_pick = None;
    app.tree.open_sketch_pick = None;
    app.tree.reveal_session = Some(app.session.uid);
}

/// Guard request creation and presentation even when a session changes after frame begin.
pub(crate) fn sync_reveals(app: &mut SolveApp) {
    if app.tree.reveal_session.is_some_and(|session| session != app.session.uid) {
        discard_reveals(app);
    }
    if app.tree.reveal_source.as_ref().is_some_and(|source| source.session != app.session.uid) {
        app.tree.reveal = None;
        app.tree.reveal_source = None;
    }
    app.tree.reveal_session = Some(app.session.uid);
}

pub(crate) fn take_reveals(app: &mut SolveApp) -> PendingReveals {
    sync_reveals(app);
    app.tree.view_pick = None;
    PendingReveals {
        session: Some(app.session.uid),
        body: app.tree.reveal.take(),
        construction: app.tree.reveal_construction.take(),
        source: app.tree.reveal_source.take(),
        occurrence: app.tree.reveal_occurrence.take(),
        feature: app.tree.reveal_feature.take(),
        timeline: app.tree.timeline_reveal.take(),
    }
}

pub(crate) fn restore_reveals(app: &mut SolveApp, pending: PendingReveals) {
    discard_reveals(app);
    if pending.session == Some(app.session.uid) {
        app.tree.reveal = pending.body;
        app.tree.reveal_construction = pending.construction;
        app.tree.reveal_source = pending.source;
        app.tree.reveal_occurrence = pending.occurrence;
        app.tree.reveal_feature = pending.feature;
        app.tree.timeline_reveal = pending.timeline;
    }
}

pub(crate) fn request_timeline_reveal(app: &mut SolveApp, id: u64) {
    sync_reveals(app);
    app.tree.timeline_reveal = Some(id);
}

impl FolderPick {
    fn current(&self, app: &SolveApp) -> bool {
        self.session == app.session.uid && std::ptr::eq(self.doc.as_ptr(), Arc::as_ptr(&app.session.doc))
    }
}

impl TreeState {
    pub(crate) fn for_session(session: u64) -> Self {
        Self { reveal_session: Some(session), ..Default::default() }
    }

    pub(crate) fn clear_folder_pick(&mut self) {
        self.picked_folder = None;
        self.picked_named = None;
    }

    /// Open a row. A placement's row is noted open in `expanded` as well, because it starts
    /// closed unless the "Components start open" preference is on (#9274).
    pub(crate) fn open_row(&mut self, key: &str) {
        self.collapsed.remove(key);
        if is_placement_key(key) && !self.expanded.contains(key) {
            self.expanded.insert(key.to_owned());
        }
    }

    /// Close a row, whichever way its placement starts.
    pub(crate) fn close_row(&mut self, key: &str) {
        if !self.collapsed.contains(key) {
            self.collapsed.insert(key.to_owned());
        }
        if is_placement_key(key) {
            self.expanded.remove(key);
        }
    }

    fn remember(&mut self, key: &str) {
        self.content.current_mut().remember(key);
        self.name_row(key);
    }

    /// Note a row's key by its identity in the panel, for a Shift range that names it.
    pub(crate) fn name_row(&mut self, key: &str) {
        self.node_keys.entry(node_id(key)).or_insert_with(|| key.to_owned());
    }
}

// ---------------------------------------------------------------------------------------------
// Queries used by the menus
// ---------------------------------------------------------------------------------------------

/// Is a sketch shown itself (its eye)? A hidden Sketches folder or component still keeps it out
/// of the viewport (`solidcraft_engine::view::sketch_shown`). A used sketch the open dialog
/// shows for its feature counts as shown, so one click on its eye hides it, and nothing is kept
/// shown after the dialog closes.
pub fn sketch_visible(app: &SolveApp, id: u64) -> bool {
    sketch_visible_at(app, id, None)
}

fn sketch_visible_at(app: &SolveApp, id: u64, path: Option<&[u64]>) -> bool {
    if app.session.sketch_hidden(id, path) {
        return false;
    }
    app.session.feature_edit_sketch == Some(id)
        || app.session.visibility.shown_sketches.contains(&id)
        || !solidcraft_engine::view::sketch_consumed(&app.session, id)
}

pub fn set_sketch_visible(app: &mut SolveApp, id: u64, on: bool) {
    // Through the command, so showing or hiding a sketch is an undo step too (#2219).
    let _ = app.run("browser.visibility", json!({ "items": [id], "visible": on }));
}

pub fn redefine_sketch(app: &mut SolveApp, id: u64) {
    app.tree.redefine = Some(id);
    app.tree.redefine_draft = Some(crate::sketch_attachment_ui::Draft::new(app, id));
}

fn find_group(app: &SolveApp, id: ObjectId) -> Option<&solidcraft_engine::doc::BrowserGroup> {
    app.session.doc.browser_groups.iter().find(|g| g.id == id)
}

/// World bodies of a component picked in the tree. The root is the whole design; a nested
/// component is its own placement, including bodies inside it.
pub(crate) fn bodies_of_component(app: &SolveApp, id: u64) -> Vec<String> {
    let world = crate::open_meshing::session_world(&app.session);
    // Sets, not lists: the root of a design of thousands of bodies otherwise compared every name
    // with every other, twice, each time a row asked.
    let present: std::collections::HashSet<&str> = world.bodies.iter().map(|b| b.name.as_str()).collect();
    let names: Vec<String> = if id == 0 {
        world.bodies.iter().map(|b| b.name.clone()).collect()
    } else {
        let mut names = Vec::new();
        // Every placement of the component (#30679): a component shown in several places hides
        // and shows through all of them, the way its Delete reaches all, not just the first.
        let paths = app.session.doc.component_placement_paths(id).unwrap_or_else(|| vec![app.session.doc.first_path(id)]);
        for path in &paths {
            if !path.is_empty()
                && let Ok(more) = app.session.occurrence_bodies(path, true)
            {
                names.extend(more);
            }
        }
        names.extend(crate::context_menu::component_bodies(app, id));
        names
    };
    let mut seen = std::collections::HashSet::new();
    names.into_iter().filter(|n| present.contains(n.as_str()) && !app.session.body_removed_later(n) && seen.insert(n.clone())).collect()
}

/// A component row's visibility control acts on the whole Browser multi-selection if the
/// clicked row is in it. A row outside the selection acts on that row alone (#18716).
pub(crate) fn selected_component_bodies(app: &SolveApp, clicked: u64) -> Vec<String> {
    let selected = &app.tree.picked_components;
    let ids = if clicked != 0 && selected.contains(&clicked) && selected.len() > 1 { selected.clone() } else { vec![clicked] };
    let mut seen = std::collections::HashSet::new();
    ids.into_iter().flat_map(|id| bodies_of_component(app, id)).filter(|name| seen.insert(name.clone())).collect()
}

/// A selected placement row acts on the selected occurrences. An unselected row acts on its
/// own placement. Full paths distinguish instances.
pub(crate) fn selected_occurrence_paths(app: &SolveApp, clicked: &[u64]) -> Vec<Vec<u64>> {
    let selected: Vec<Vec<u64>> = app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Occurrence { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    if selected.iter().any(|path| path.as_slice() == clicked) { selected } else { vec![clicked.to_vec()] }
}

/// A drag over eye controls has one target visibility for the entire gesture.
/// Without a drag, use the current state of the selected batch (#18716).
fn selected_eye_visible(ctx: &egui::Context, fallback: bool) -> bool {
    ctx.data(|d| d.get_temp::<bool>(crate::ui_kit::eye_drag_id())).unwrap_or(fallback)
}

#[cfg(test)]
#[test]
fn selected_eye_drag_reuses_its_first_visibility_target() {
    let ctx = egui::Context::default();
    assert!(selected_eye_visible(&ctx, true));
    assert!(!selected_eye_visible(&ctx, false));
    ctx.data_mut(|d| d.insert_temp(crate::ui_kit::eye_drag_id(), false));
    assert!(!selected_eye_visible(&ctx, true), "later selected rows keep the drag's hide target");
    ctx.data_mut(|d| d.insert_temp(crate::ui_kit::eye_drag_id(), true));
    assert!(selected_eye_visible(&ctx, false), "later selected rows keep the drag's show target");
}

/// How a browser click changes a dialog input that takes bodies.
enum Take {
    /// A second click on the same set removes it.
    Toggle,
    /// Bodies already picked stay: a Shift range, and a component's row in As-Built and Rigid
    /// Group ([`crate::dialogs_assembly::row_picks_bodies`]).
    Add,
}

/// Put these bodies into the open dialog's active input, the same way as clicking each one
/// ([`pick_from_browser`]). Returns false when that input does not take bodies, so the click
/// keeps its ordinary meaning. A Shift range only adds; a group toggles, and so does a component
/// except in As-Built and Rigid Group, which decide per row.
fn offer_bodies(app: &mut SolveApp, names: &[String], take: Take) -> bool {
    let world = crate::open_meshing::session_world(&app.session);
    let picked: Vec<Sel> =
        names.iter().filter(|n| world.body(n).is_some() && !app.session.body_removed_later(n)).map(|n| Sel::Body { name: n.clone() }).collect();
    if picked.is_empty() {
        return false;
    }
    // The chat's picker takes them into Bodies whichever list is active (#11318).
    if let Some(d) = app.dialog.as_mut() {
        d.activate_input_taking(crate::selection::BODIES);
    }
    if !dialog_takes_body(app) || app.dialog.as_ref().is_some_and(|d| d.takes_components()) {
        return false;
    }
    let Some(mut d) = app.dialog.take() else { return false };
    for body in picked {
        if !d.active_input().is_some_and(|i| i.accept & crate::selection::BODIES != 0) {
            break;
        }
        if matches!(take, Take::Add) && d.active_input().is_some_and(|i| i.items.contains(&body)) {
            continue;
        }
        d.pick(&app.session, body);
    }
    app.dialog = Some(d);
    true
}

/// The bodies in a group (none for sketch and plane groups). In a placement (`placed`) they are
/// the bodies that placement shows, under their placed names; `state` is the one `placed` was
/// indexed from.
fn group_bodies(app: &SolveApp, state: &solidcraft_engine::doc::ModelState, id: ObjectId, placed: Placed<'_>) -> Vec<String> {
    if find_group(app, id).is_none_or(|g| g.folder != "bodies") {
        return Vec::new();
    }
    // Only bodies the placed world holds: none when it cannot be placed, or the placement is gone.
    let world = crate::open_meshing::session_world(&app.session);
    let mut bodies = crate::browser_search::group_world_bodies_placed(&app.session, state, id, placed);
    bodies.retain(|b| world.body(b).is_some());
    bodies
}

/// Whether a group, the groups inside it and every item in them all show. If they do, Alt-click
/// on the group's eye and the group's menu hide them all. If not, they show them all (#26012).
pub(crate) fn group_contents_shown(app: &SolveApp, id: ObjectId, scope: &str) -> bool {
    let path = scope_path(scope);
    let state = app.session.model.state();
    // In a placement, one index names every body (`WorldNames`), not a scan of the design each.
    let names = (!path.is_empty()).then(|| solidcraft_engine::doc::WorldNames::new(&app.session.doc, &state));
    group_contents_shown_placed(app, id, scope, names.as_ref().map(|names| (names, path.as_slice())))
}

/// [`group_contents_shown`] with the placement's names already indexed (`placed`).
fn group_contents_shown_placed(app: &SolveApp, id: ObjectId, scope: &str, placed: Placed<'_>) -> bool {
    let doc = &app.session.doc;
    doc.browser_groups
        .iter()
        .filter(|g| doc.group_within(g.id, id))
        .all(|g| !app.session.folder_hidden(&format!("{scope}/g{}", g.id)) && g.item_keys().all(|key| group_item_shown(app, g, key, placed)))
}

/// Whether a group's item shows itself (its own eye), by the key the group lists it under. In a
/// placement (`placed`: the design's names and the placement's path) a body is the one that
/// placement shows, under its placed name.
fn group_item_shown(app: &SolveApp, g: &solidcraft_engine::doc::BrowserGroup, key: &str, placed: Placed<'_>) -> bool {
    let v = &app.session.visibility;
    match (g.folder.as_str(), placed) {
        ("bodies", Some((names, path))) => !v.hidden_bodies.contains(&names.name(key, g.component, path)),
        ("bodies", None) => !v.hidden_bodies.iter().any(|b| b == key),
        ("sketches", _) => key.parse().is_ok_and(|id| sketch_visible_at(app, id, placed.map(|(_, path)| path))),
        ("components", _) => {
            let Ok(occ_id) = key.parse::<u64>() else { return true };
            let mut child_path = placed.map_or_else(Vec::new, |(_, p)| p.to_vec());
            child_path.push(occ_id);
            !app.session.occurrence_hidden(&child_path)
        }
        _ => key.parse().ok().and_then(|id| app.session.doc.feature(id)).is_none_or(|f| !v.hidden_origin.contains(&f.name)),
    }
}

/// Show everything in a group, or hide it all when all of it shows, as one undo step (#26012).
pub fn toggle_group_contents(app: &mut SolveApp, id: ObjectId, scope: &str) {
    let show = !group_contents_shown(app, id, scope);
    let _ = app.run("browser.visibility", json!({ "tree_folders": [format!("{scope}/g{id}")], "contents": true, "visible": show }));
}

/// Whether a component's Bodies folder, its groups and every body it lists all show. If they do,
/// Alt-click on the folder's eye and the folder's menu hide them all. If not, they show them all
/// (#29120).
pub(crate) fn bodies_folder_shown(app: &SolveApp, component: u64, scope: &str) -> bool {
    let doc = &app.session.doc;
    if app.session.folder_hidden(&format!("{scope}/bodies"))
        || doc
            .browser_groups
            .iter()
            .filter(|g| g.component == component && g.folder == "bodies")
            .any(|g| app.session.folder_hidden(&format!("{scope}/g{}", g.id)))
    {
        return false;
    }
    if app.session.visibility.hidden_bodies.is_empty() {
        return true;
    }
    let path = scope_path(scope);
    let state = app.session.model.state();
    let names = (!path.is_empty()).then(|| solidcraft_engine::doc::WorldNames::new(doc, &state));
    let hidden: std::collections::HashSet<&str> = app.session.visibility.hidden_bodies.iter().map(String::as_str).collect();
    model_body_indices(app, component).into_iter().filter_map(|i| state.bodies.get(i)).filter(|b| !app.session.body_removed_later(&b.name)).all(|b| {
        match &names {
            Some(names) => !hidden.contains(names.name(&b.name, component, &path).as_str()),
            None => !hidden.contains(b.name.as_str()),
        }
    })
}

/// Show every body in a Bodies folder, or hide them all when all of them show, as one undo step
/// (#29120).
pub fn toggle_bodies_folder(app: &mut SolveApp, component: u64, scope: &str) {
    let show = !bodies_folder_shown(app, component, scope);
    let _ = app.run("browser.visibility", json!({ "tree_folders": [format!("{scope}/bodies")], "contents": true, "visible": show }));
}

/// Whether a component's Sketches folder, its groups and every sketch it lists all show. If they
/// do, Alt-click on the folder's eye and the folder's menu hide them all. If not, they show them
/// all (#29117).
pub(crate) fn sketches_folder_shown(app: &SolveApp, component: u64, scope: &str) -> bool {
    let doc = &app.session.doc;
    let path = scope_path(scope);
    !app.session.folder_hidden(&format!("{scope}/sketches"))
        && doc
            .browser_groups
            .iter()
            .filter(|g| g.component == component && g.folder == "sketches")
            .all(|g| !app.session.folder_hidden(&format!("{scope}/g{}", g.id)))
        && model_feature_indices(app, component, true)
            .into_iter()
            .filter_map(|i| doc.features.get(i))
            .all(|f| sketch_visible_at(app, f.id, Some(&path)))
}

/// Show every sketch in a Sketches folder, or hide them all when all of them show, as one undo
/// step (#29117).
pub fn toggle_sketches_folder(app: &mut SolveApp, component: u64, scope: &str) {
    let show = !sketches_folder_shown(app, component, scope);
    let _ = app.run("browser.visibility", json!({ "tree_folders": [format!("{scope}/sketches")], "contents": true, "visible": show }));
}

/// Whether the Canvases folder and every canvas in it show. If they do, Alt-click on the folder's
/// eye and the folder's menu hide them all. If not, they show them all (#29121).
pub(crate) fn canvases_folder_shown(app: &SolveApp) -> bool {
    !app.session.folder_hidden(CANVASES) && app.session.doc.canvases.iter().all(|c| c.visible)
}

/// Show every canvas, or hide them all when all of them show, as one undo step (#29121).
pub fn toggle_canvases_folder(app: &mut SolveApp) {
    let show = !canvases_folder_shown(app);
    let _ = app.run("browser.visibility", json!({ "tree_folders": [CANVASES], "contents": true, "visible": show }));
}

pub fn group_name(app: &SolveApp, id: ObjectId) -> Option<String> {
    find_group(app, id).map(|g| g.name.clone())
}

/// The placement a folder's scope key names: `c0` the design, `o:<ids>` a placement's path.
fn scope_path(scope: &str) -> Vec<u64> {
    scope.strip_prefix("o:").map(|ids| ids.split('/').filter_map(|id| id.parse().ok()).collect()).unwrap_or_default()
}

/// Whether a folder or group's scope key is a row the browser draws for `component`: the design's
/// own (`c0`, the root only), or a placement of it, spelt as the browser keys it (`o:12/3`, not
/// `o:012/3`: the rows' state is kept by that key).
pub(crate) fn scope_shows(app: &SolveApp, scope: &str, component: u64) -> bool {
    if component == 0 && scope == "c0" {
        return true;
    }
    let path = scope_path(scope);
    is_placement_key(scope) && occurrence_key(&path) == scope && app.session.occurrence_placement(&path).is_ok_and(|p| p.component == component)
}

/// Paste on a Bodies or Sketches folder or group: copied (or cut) bodies, or copied sketches and
/// features, go into its component (that placement), and into the group.
fn paste_item(app: &SolveApp, component: u64, scope: &str, folder: &str, group: Option<ObjectId>) -> Item {
    let mut item = Item::action("ui.paste", "Paste", "paste")
        .key(&crate::ui_kit::chord_label("Ctrl+V"))
        .with(json!({ "component": component, "path": scope_path(scope), "group": group, "folder": folder }));
    item.enabled = if folder == "sketches" { crate::edit_clipboard::pasting_features(app) } else { crate::edit_clipboard::pasting_bodies(app) };
    item
}

/// The menu of a group row.
pub fn group_items(app: &SolveApp, id: ObjectId, scope: &str) -> Vec<Item> {
    let Some(g) = find_group(app, id) else { return Vec::new() };
    let mut v = Vec::new();
    // One index of the design's names serves Move/Copy, the contents label and Isolate below.
    let path = scope_path(scope);
    let state = app.session.model.state();
    let names = (!path.is_empty()).then(|| solidcraft_engine::doc::WorldNames::new(&app.session.doc, &state));
    let placed = names.as_ref().map(|names| (names, path.as_slice()));
    let bodies = group_bodies(app, &state, id, placed);
    // First, as in a body's menu: every body in the group and the groups inside it (#36443).
    if g.folder == "bodies" {
        let free = !bodies.is_empty() && !bodies.iter().any(|b| app.session.visibility.locked_bodies.contains(b));
        v.extend([Item::action("ui.moveBodies", "Move/Copy", "move").with(json!({ "bodies": bodies, "only": true })).on(free), Item::sep()]);
    }
    // Paste beside Rename, as the clipboard sits beside Delete and Rename in every menu.
    if g.folder == "bodies" || g.folder == "sketches" {
        v.push(paste_item(app, g.component, scope, &g.folder, Some(id)));
    }
    // A group inside this one, unless it is already as deep as groups go.
    if app.session.doc.group_level(id) < solidcraft_engine::doc::MAX_GROUP_NESTING {
        v.push(
            Item::action("ui.newGroup", "New Group", "folder")
                .with(json!({ "component": g.component, "folder": g.folder, "parent": id, "path": scope_path(scope) })),
        );
    }
    v.extend([
        Item::action("ui.rename", "Rename", "rename").key("F2").with(json!({ "group": id })),
        Item::action("ui.ungroup", "Ungroup", "folder").with(json!({ "group": id })),
    ]);
    // a weld group shows and hides by its row's eye, which is its welds' own (W41)
    if g.folder == "welds" || g.folder == "weld_symbols" {
        return v;
    }
    v.extend([
        Item::sep(),
        // The group itself: its items keep their own state.
        Item::action("ui.folderVisible", "Show/Hide", "eye").key("V").with(json!({ "key": format!("{scope}/g{id}") })),
    ]);
    // Everything in the group at once; Alt-click on the group's eye does the same (#26012).
    let label =
        if group_contents_shown_placed(app, id, scope, placed) { tr!("browser.group_contents_hide") } else { tr!("browser.group_contents_show") };
    let mut contents = Item::action("ui.groupContentsVisible", label, "eye").with(json!({ "group": id, "scope": scope }));
    contents.tip = Some(tr!("browser.group_contents_tip").into());
    v.push(contents);
    if g.folder == "bodies" {
        v.push(isolate_bodies_item(app, &bodies));
    } else if g.folder == "components" {
        let paths = crate::browser_search::component_group_paths(&app.session, id, &path);
        if let Some(first) = paths.first() {
            let has_bodies = paths.iter().any(|p| !app.session.occurrence_bodies(p, true).unwrap_or_default().is_empty());
            if has_bodies {
                let mut iso = crate::context_menu::isolate_occurrence_item(app, first);
                if paths.len() > 1 {
                    iso.params = Some(json!({ "paths": paths }));
                }
                v.push(iso);
            }
        }
    }
    let fold_params = if path.is_empty() { json!({ "group": id }) } else { json!({ "path": path, "group": id }) };
    v.push(Item::sep());
    v.push(Item::action("browser.expand_all", tr!("ui.browser_expand_below"), "folder").with(fold_params.clone()));
    v.push(Item::action("browser.expand_visible", tr!("ui.browser_expand_visible_below"), "folder").with(fold_params.clone()));
    v.push(Item::action("browser.collapse_all", tr!("ui.browser_collapse_below"), "folder").with(fold_params));
    v
}

/// Move Sketches to Their Parts (`component.move_sketches.to_parts`) for `sketches` (ids). They
/// go as numbers: a string is a name first, and a sketch may be named like another one's id.
pub(crate) fn sketches_to_parts_item(sketches: Vec<String>) -> Item {
    let ids: Vec<u64> = sketches.iter().filter_map(|k| k.parse().ok()).collect();
    Item::action("component.move_sketches.to_parts", "Move Sketches to Their Parts", "move").with(json!({ "sketches": ids }))
}

/// The menu of the Canvases folder.
fn canvases_folder_items(app: &SolveApp) -> Vec<Item> {
    // Every canvas at once; Alt-click on the folder's eye does the same (#29121).
    let label = if canvases_folder_shown(app) { tr!("browser.canvases_hide_all") } else { tr!("browser.canvases_show_all") };
    let mut contents = Item::action("ui.canvasesFolderVisible", label, "eye");
    // The tip names no kind of item, so it is the Bodies folder's.
    contents.tip = Some(tr!("browser.bodies_all_tip").into());
    vec![Item::action("ui.folderVisible", "Show/Hide", "eye").key("V").with(json!({ "key": CANVASES })), contents]
}

/// The menu of a folder row (Bodies, Sketches, Construction, Canvases).
pub fn folder_items(app: &SolveApp, component: u64, folder: &str, scope: &str) -> Vec<Item> {
    if folder == "annotations" {
        return crate::model_annotations::folder_items(app, component);
    }
    if folder == "welds" || folder == "weld_symbols" {
        return weld_folder_items(app, folder);
    }
    if folder == "canvases" {
        return canvases_folder_items(app);
    }
    if folder == "origin" {
        return vec![Item::action("ui.folderVisible", "Show/Hide", "eye").key("V").with(json!({"key":format!("{scope}/origin")}))];
    }
    let sel: Vec<String> = selected_keys(app, component, folder);
    let all = entries(app, component, folder);
    let mut v = Vec::new();
    if folder == "bodies" {
        let bodies: Vec<String> = all.iter().map(|e| e.key.clone()).collect();
        v.push(paste_item(app, component, scope, folder, None));
        v.push(Item::action("component.from_bodies", "Create Components from Bodies", "component").with(json!({ "bodies": bodies })));
    }
    if folder == "sketches" {
        v.push(paste_item(app, component, scope, folder, None));
        // The folder's selected sketches, or all of them, go to the part whose face they are on (#10218).
        if !app.session.doc.components.is_empty() && !all.is_empty() {
            let sketches = if sel.is_empty() { all.iter().map(|e| e.key.clone()).collect() } else { sel.clone() };
            v.push(sketches_to_parts_item(sketches));
        }
    }
    let path = scope_path(scope);
    v.push(Item::action("ui.newGroup", "New Group", "folder").with(json!({ "component": component, "folder": folder, "path": path })));
    if sel.len() > 1 {
        v.push(
            Item::action("ui.groupSelected", "Group Selected", "folder")
                .with(json!({ "component": component, "folder": folder, "items": sel, "path": path })),
        );
    }
    v.push(Item::sep());
    v.push(Item::action("ui.folderVisible", "Show/Hide", "eye").key("V").with(json!({ "key": format!("{scope}/{folder}") })));
    if folder == "bodies" {
        // Every body in the folder at once; Alt-click on the folder's eye does the same (#29120).
        let label = if bodies_folder_shown(app, component, scope) { tr!("browser.bodies_hide_all") } else { tr!("browser.bodies_show_all") };
        let mut contents = Item::action("ui.bodiesFolderVisible", label, "eye").with(json!({ "component": component, "scope": scope }));
        contents.tip = Some(tr!("browser.bodies_all_tip").into());
        v.push(contents);
    }
    if folder == "sketches" {
        // Every sketch in the folder at once; Alt-click on the folder's eye does the same (#29117).
        let label = if sketches_folder_shown(app, component, scope) { tr!("browser.sketches_hide_all") } else { tr!("browser.sketches_show_all") };
        let mut contents = Item::action("ui.sketchesFolderVisible", label, "eye").with(json!({ "component": component, "scope": scope }));
        contents.tip = Some(tr!("browser.sketches_all_tip").into());
        v.push(contents);
    }
    v.push(Item::action("ui.showAll", "Show All", "eye").key(&crate::keymap::display_for(app, "browser.show_all").unwrap_or_default()));
    v.push(crate::context_menu::cmd(app, "browser.swap_visibility", "Swap Shown and Hidden"));
    if matches!(folder, "bodies" | "sketches" | "construction") {
        let fold_params =
            if path.is_empty() { json!({ "component": component, "folder": folder }) } else { json!({ "path": path, "folder": folder }) };
        v.push(Item::sep());
        v.push(Item::action("browser.expand_all", tr!("ui.browser_expand_below"), "folder").with(fold_params.clone()));
        v.push(Item::action("browser.expand_visible", tr!("ui.browser_expand_visible_below"), "folder").with(fold_params.clone()));
        v.push(Item::action("browser.collapse_all", tr!("ui.browser_collapse_below"), "folder").with(fold_params));
    }
    v
}

/// A component's or placement's menu, while its Bodies folder is folded away (#4217), takes the
/// folder's items it lacks: Create Components from Bodies and Group Selected (New Group and Show
/// All are on every component's menu).
pub fn folded_folder_items(app: &SolveApp, target: &Target) -> Vec<Item> {
    let (comp, scope) = match target {
        Target::Component { id } => (*id, format!("c{id}")),
        Target::Occurrence { path } => match app.session.occurrence_placement(path) {
            Ok(placement) => (placement.component, occurrence_key(path)),
            Err(_) => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    let count = entries(app, comp, "bodies").len();
    if !bodies_folded(app, comp, &scope, count) {
        return Vec::new();
    }
    // Components from a component's only body would just nest it one level deeper.
    let items: Vec<_> = folder_items(app, comp, "bodies", &scope)
        .into_iter()
        .filter(|i| i.id == "ui.groupSelected" || (i.id == "component.from_bodies" && count > 1))
        .collect();
    if items.is_empty() {
        return items;
    }
    std::iter::once(Item::sep()).chain(items).collect()
}

/// The menu of the Origin folder.
pub fn origin_items(app: &SolveApp) -> Vec<Item> {
    let planes = ["XY", "XZ", "YZ"].iter().all(|p| !app.session.visibility.hidden_origin.iter().any(|h| h == p));
    let axes = ["X", "Y", "Z"].iter().all(|p| !app.session.visibility.hidden_origin.iter().any(|h| h == p));
    vec![
        Item::action("ui.origin", "Show/Hide", "eye").key("V"),
        Item::action("ui.originAll", "Show All", "eye"),
        Item::action("ui.originPart", if planes { "Hide Planes" } else { "Show Planes" }, "plane")
            .with(json!({ "keys": ["XY", "XZ", "YZ"], "show": !planes })),
        Item::action("ui.originPart", if axes { "Hide Axes" } else { "Show Axes" }, "axis").with(json!({ "keys": ["X", "Y", "Z"], "show": !axes })),
    ]
}

/// Show or hide a browser folder or group itself, by tree key (`c0/bodies`, `o:4/g7`): its
/// items keep their own state, and hiding or showing them never changes it.
pub fn toggle_folder(app: &mut SolveApp, key: &str) {
    let _ = app.run("browser.visibility", json!({ "tree_folders": [key], "visible": app.session.folder_hidden(key) }));
}

/// A drag over the eyes is one undo step (#9680). When the button goes down the undo history and the
/// hidden items are noted; when it comes up, the steps the drag made are merged into the first of
/// them. Runs every frame, whatever else is open, so a release is never missed.
pub(crate) fn eye_drag_frame(app: &mut SolveApp, ctx: &egui::Context) {
    crate::semantic_content::ensure_session(app, ctx);
    let (pressed, down) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
    if pressed && app.tree.eye_press.is_none() {
        let start = crate::undo_merge::GestureStart::of(&app.session.undo);
        app.tree.eye_press = Some((app.session.uid, app.session.doc.clone(), start, without_origin(app.session.visibility.clone())));
    }
    if down {
        return;
    }
    end_eye_drag(app, ctx);
}

/// Also called when the presentation holding the gesture disappears while the button is down.
pub(crate) fn end_eye_drag(app: &mut SolveApp, ctx: &egui::Context) {
    let capture = crate::semantic_content::release_eye(ctx);
    let dragged = ctx.data_mut(|d| d.remove_temp::<bool>(crate::ui_kit::eye_drag_id())).is_some();
    merge_eye_drag(app, dragged && capture.is_none_or(|source| source.session == app.session.uid));
}

/// An eye drag ended (`dragged`): the steps it made since the button went down become one.
pub(crate) fn merge_eye_drag(app: &mut SolveApp, dragged: bool) {
    let Some((_, doc, start, visibility)) = app.tree.eye_press.take().filter(|(session, ..)| dragged && *session == app.session.uid) else {
        return;
    };
    // The drag's first step goes back to the design and visibility at the press; another's is left alone.
    let undo = &mut app.session.undo;
    if start.first_step(undo).is_some_and(|s| Arc::ptr_eq(&s.doc, &doc) && without_origin(s.visibility.clone()) == visibility) {
        start.fold(undo);
    }
}

pub(crate) fn discard_eye_press(app: &mut SolveApp) {
    app.tree.eye_press = None;
}

/// The Origin's own eye is not an undo step (`set_origin_shown`), so the drag's steps do not hold it:
/// it is left out of the comparison.
fn without_origin(mut visibility: solidcraft_engine::Visibility) -> solidcraft_engine::Visibility {
    visibility.origin_hidden = None;
    visibility
}

/// A folder shortcut target lasts until another click, Escape, or a change of design/model.
/// Visibility changes keep the document snapshot, so V can toggle the same folder again.
pub(crate) fn update_folder_pick(app: &mut SolveApp, ctx: &egui::Context) {
    if ctx.input(|i| i.pointer.any_pressed() || i.key_pressed(egui::Key::Escape))
        || app.tree.picked_folder.as_ref().is_some_and(|pick| !pick.current(app))
    {
        app.tree.clear_folder_pick();
    }
    crate::section_look_at::drop_stale(app);
}

fn pick_folder(app: &mut SolveApp, key: &str) {
    app.tree.picked_folder = Some(FolderPick { key: key.into(), session: app.session.uid, doc: Arc::downgrade(&app.session.doc) });
}

/// The group whose row was clicked last (its key ends in `/g<id>`), while that pick still holds
/// and the group exists: F2 renames it (#10005).
pub(crate) fn picked_group(app: &SolveApp) -> Option<ObjectId> {
    let pick = app.tree.picked_folder.as_ref().filter(|pick| pick.current(app))?;
    let id = pick.key.rsplit_once("/g")?.1.parse().ok()?;
    find_group(app, ObjectId::numbered(id)).map(|g| g.id)
}

/// The saved view, named selection or saved section whose row was clicked last, while that pick
/// holds and it exists: F2 renames it.
pub(crate) fn picked_named(app: &SolveApp) -> Option<crate::context_menu::RenameWhat> {
    use crate::context_menu::RenameWhat;
    let what = app.tree.picked_named.as_ref()?;
    let doc = &app.session.doc;
    let exists = match what {
        RenameWhat::View(name) => doc.named_views.iter().any(|v| v.name == *name),
        RenameWhat::Selection(name) => doc.named_selections.iter().any(|s| s.name == *name),
        RenameWhat::SavedSection(name) => doc.saved_sections.iter().any(|s| s.name == *name),
        _ => false,
    };
    exists.then(|| what.clone())
}

/// A row picked for F2 that was renamed from `old` to `new` stays picked under its new name, so
/// F2 still renames it.
pub(crate) fn follow_renamed_row(app: &mut SolveApp, old: &crate::context_menu::RenameWhat, new: crate::context_menu::RenameWhat) {
    if app.tree.picked_named.as_ref() == Some(old) {
        app.tree.picked_named = Some(new);
    }
}

pub(crate) fn toggle_picked_folder(app: &mut SolveApp) -> bool {
    let Some(pick) = app.tree.picked_folder.as_ref().filter(|pick| pick.current(app)) else { return false };
    let key = pick.key.clone();
    if key == "origin" {
        app.set_origin_shown(!app.origin_shown());
    } else {
        toggle_folder(app, &key);
    }
    true
}

/// Selected browser items of the folder of a body, sketch, construction item or sibling
/// component placement, when more than one (for Group Selected in their menus).
pub fn selection_group(app: &SolveApp, target: &Target) -> Option<Value> {
    if let Target::Occurrence { path } = target {
        let occ_id = *path.last()?;
        let parent = app.session.doc.occurrences.iter().find(|o| o.id == occ_id)?.parent;
        let parent_path = &path[..path.len() - 1];
        let mut items: Vec<String> = Vec::new();
        for p in selected_occurrence_paths(app, path) {
            if p.len() == path.len()
                && p[..p.len() - 1] == *parent_path
                && let Some(&id) = p.last()
                && app.session.doc.occurrences.iter().any(|o| o.id == id && o.parent == parent)
            {
                let key = id.to_string();
                if !items.contains(&key) {
                    items.push(key);
                }
            }
        }
        return (items.len() > 1).then(|| json!({ "component": parent, "folder": "components", "items": items, "path": parent_path }));
    }
    let (comp, folder) = match target {
        Target::Body { name } => {
            let st = crate::open_meshing::session_world(&app.session);
            let b = st.body(name)?;
            (b.component, "bodies")
        }
        Target::Sketch { id } => (app.session.doc.feature(*id)?.component, "sketches"),
        Target::Plane { id } => (app.session.doc.feature(*id)?.component, "construction"),
        _ => return None,
    };
    let sel = selected_keys(app, comp, folder);
    (sel.len() > 1).then(|| json!({ "component": comp, "folder": folder, "items": sel }))
}

/// Move to Folder in the menu of a component placement, body, sketch or construction item: the groups of the folder it
/// is listed in, in the Browser's order, each one level in from the group around it, and Move out of Folder where an
/// item is in one. It acts on the items selected with the row. `None` where the folder has no group (#46219).
pub(crate) fn move_to_group(app: &SolveApp, target: &Target) -> Option<Item> {
    let (comp, folder, own) = match target {
        Target::Occurrence { path } => {
            let id = *path.last()?;
            (app.session.doc.occurrences.iter().find(|o| o.id == id)?.parent, "components", id.to_string())
        }
        Target::Body { name } => (crate::open_meshing::session_world(&app.session).body(name)?.component, "bodies", name.clone()),
        Target::Sketch { id } => (app.session.doc.feature(*id)?.component, "sketches", id.to_string()),
        Target::Plane { id } => (app.session.doc.feature(*id)?.component, "construction", id.to_string()),
        _ => return None,
    };
    let doc = &app.session.doc;
    if !doc.browser_groups.iter().any(|g| g.component == comp && g.folder == folder) {
        return None;
    }
    let items: Vec<String> = match target {
        Target::Occurrence { path } => {
            // Only its siblings: a group holds the placements of one component.
            let mut ids: Vec<u64> = selected_occurrence_paths(app, path).iter().filter_map(|path| path.last().copied()).collect();
            ids.sort_unstable();
            ids.dedup();
            ids.retain(|id| doc.occurrences.iter().any(|o| o.id == *id && o.parent == comp));
            displayed_placement_keys(doc, comp, &ids, &doc.ordered_entries(comp, folder, None))
        }
        Target::Body { name } => {
            // A row of a further copy of the component has a name of its own; the folder lists the definition's.
            let frames = doc.body_frames_with_source(&app.session.model.state());
            let listed = |name: &str| frames.iter().find(|(world, ..)| world == name).map_or(name, |(_, source, ..)| source).to_owned();
            let picked: Vec<&str> =
                app.session.selection.iter().filter_map(|s| if let Sel::Body { name } = s { Some(name.as_str()) } else { None }).collect();
            let keys: Vec<String> = if picked.contains(&name.as_str()) { picked.into_iter().map(listed).collect() } else { vec![listed(name)] };
            entries(app, comp, folder).into_iter().map(|e| e.key).filter(|key| keys.contains(key)).collect()
        }
        _ => {
            let all = entries(app, comp, folder);
            let selected: Vec<String> = all.iter().filter(|e| e.selected).map(|e| e.key.clone()).collect();
            if selected.contains(&own) { selected } else { all.into_iter().filter(|e| e.key == own).map(|e| e.key).collect() }
        }
    };
    if items.is_empty() {
        return None;
    }
    let to = |group: Option<ObjectId>| json!({ "component": comp, "folder": folder, "items": items, "group": group });
    let groups_in = |holder: Option<ObjectId>, indent: usize| -> Vec<(ObjectId, usize)> {
        let inside = doc.ordered_entries(comp, folder, holder).into_iter().rev();
        inside.filter_map(|e| if let BrowserEntry::Group(id) = e { Some((id, indent)) } else { None }).collect()
    };
    let mut rows = Vec::new();
    // The groups still to list, the next one last.
    let mut left = groups_in(None, 0);
    while let Some((id, indent)) = left.pop() {
        let Some(group) = doc.browser_group(id) else { continue };
        let already = items.iter().all(|key| group.has_item(key)).then(|| tr!("timeline.already_in_folder").to_string());
        let mut row = Item::action("browser.move", &group.name, "folder").with(to(Some(id))).off_because(already);
        row.indent = indent;
        rows.push(row);
        if indent < solidcraft_engine::doc::MAX_GROUP_NESTING {
            left.extend(groups_in(Some(id), indent + 1));
        }
    }
    if items.iter().any(|key| doc.group_of_item(comp, folder, key).is_some()) {
        rows.push(Item::sep());
        rows.push(Item::action("browser.move", tr!("timeline.move_out_of_folder"), "folder").with(to(None)));
    }
    Some(Item::submenu("ui.moveToGroup", tr!("timeline.move_to_group"), "folder", rows))
}

/// The group holding an item in a component's folder, then the groups holding that one, out to the
/// folder.
fn group_chain(app: &SolveApp, component: u64, folder: &str, key: &str) -> Vec<ObjectId> {
    let doc = &app.session.doc;
    std::iter::successors(doc.group_of_item(component, folder, key).map(|g| g.id), |id| doc.browser_group(*id).and_then(|g| g.parent))
        .take(solidcraft_engine::doc::MAX_GROUP_NESTING + 1)
        .collect()
}

/// Group actions from the menus.
pub fn group_action(app: &mut SolveApp, action: &str, p: &Value) {
    match action {
        "ui.newGroup" | "ui.groupSelected" => {
            let folder = p.get("folder").and_then(Value::as_str).unwrap_or("bodies");
            let comp = p.get("component").and_then(Value::as_u64).unwrap_or(0);
            let items = p.get("items").cloned().unwrap_or(json!([]));
            let parent = p.get("parent").and_then(ObjectId::from_json);
            // The placement whose menu it was (`path`): its rows fold under its own key, `o:<ids>`.
            let path: Vec<u64> =
                p.get("path").and_then(Value::as_array).map(|ids| ids.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
            if let Ok(r) = app.run("browser.group", json!({ "component": comp, "folder": folder, "items": items, "parent": parent }))
                && let Some(g) = r.get("group").and_then(ObjectId::from_json)
            {
                // The new group shows open, in its open folder and group, under its placement's
                // row and the placements above that one, which start closed (#27732).
                let start_open = rows_start_open(app);
                let placement_start_open = app.preferences.browser_components_open && start_open;
                for depth in 1..=path.len() {
                    if let Some(above) = path.get(..depth) {
                        set_open(app, &occurrence_key(above), placement_start_open, true);
                    }
                }
                let scope = if path.is_empty() { format!("c{comp}") } else { occurrence_key(&path) };
                if let Some(parent) = parent {
                    set_open(app, &format!("{scope}/g{parent}"), start_open, true);
                }
                if folder != "components" {
                    set_open(app, &format!("{scope}/{folder}"), start_open, true);
                }
                set_open(app, &format!("{scope}/g{g}"), start_open, true);
            }
        }
        "ui.ungroup" => {
            if let Some(g) = p.get("group") {
                let _ = app.run("browser.ungroup", json!({ "group": g }));
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------------------------

/// The floating card's inner margin: the header highlight sits this far from the card's top, left
/// and right edges, so its corners are concentric with the card's.
const INDENT: f32 = 14.0;
use crate::ui_kit::browser::{self as panel, Dragged, How, NodeId, Payload, Rows, Selectable, Zone};

fn row_rect(ui: &egui::Ui) -> Rect {
    crate::ui_kit::tree_row_rect(ui, &Row { compact: compact_tree(ui), ..Default::default() })
}

/// One row's look.
pub(crate) use crate::ui_kit::{Mark, Row, Status};

fn compact_tree(ui: &egui::Ui) -> bool {
    ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("sc_compact_tree"))).unwrap_or(false)
}

/// Where tree rows put their eye this frame (Preferences › Interface, #8718).
pub(crate) fn publish_row_prefs(app: &SolveApp, ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::unique("sc_tree_eye_left"), app.preferences.browser_eye_left);
        d.insert_temp(egui::Id::unique("sc_tree_dialog_open"), app.dialog.is_some());
    });
}

fn eye_left(ui: &egui::Ui) -> bool {
    ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("sc_tree_eye_left"))).unwrap_or(false)
}

/// A Browser row's identity in the panel: its tree key, hashed the same way every frame. Tree keys
/// are unique in the Browser, so the hash is too.
pub(crate) fn node_id(key: &str) -> NodeId {
    egui::Id::unique(("sc_browser_row", key)).value()
}

/// The kinds of rows the Browser drags, one number each: a folder's items or groups, placements,
/// and a drawing's sheets (`drawing_workspace::browser`).
const DRAG_ITEMS: u32 = 0;
const DRAG_PLACEMENTS: u32 = 1;
pub(crate) const DRAG_SHEETS: u32 = 2;

/// The kinds of Browser items a Shift range spans: one kind at a time, so a range from a body
/// never takes joints. The model's items (placements, bodies, features) are one kind; the rows
/// picked into their own lists are each theirs.
pub(crate) mod class {
    pub(crate) const MODEL: u32 = 0;
    pub(crate) const COMPONENT: u32 = 1;
    pub(crate) const JOINT: u32 = 2;
    pub(crate) const LINK: u32 = 3;
    pub(crate) const CANVAS: u32 = 4;
    pub(crate) const HISTORY_FOLDER: u32 = 5;
    pub(crate) const NOTE: u32 = 6;
    pub(crate) const SKETCH_GROUP: u32 = 7;
    pub(crate) const SKETCH_LINK: u32 = 8;
    pub(crate) const SKETCH_PATTERN: u32 = 9;
    pub(crate) const VIEW: u32 = 10;
    pub(crate) const RENDER: u32 = 11;
    pub(crate) const WELD: u32 = 12;
    pub(crate) const SECTION: u32 = 13;
}

/// What a Browser row is beyond its look: its tree key, whether it is an item of the selection
/// (in the order a Shift range spans) and of which [`class`], the kind it drags as, the drops it
/// takes and its rule for them. An item is what the arrow keys select (#27402).
#[derive(Default)]
pub(crate) struct Spec<'a> {
    pub(crate) key: &'a str,
    pub(crate) item: bool,
    pub(crate) class: u32,
    pub(crate) drag: Option<u32>,
    pub(crate) drops: panel::Drops,
    pub(crate) accept: Option<&'a dyn Fn(&Dragged, Zone) -> bool>,
}

/// Rows dropped on a row: where they land on it, the presentation they were dragged in and what
/// they are.
pub(crate) struct Dropped {
    pub(crate) zone: Zone,
    pub(crate) source: panel::Source,
    pub(crate) data: Option<Payload>,
}

/// A row's response as the Browser's handlers read it: the panel's events for the row.
#[derive(Default)]
pub(crate) struct Hit {
    pub(crate) rect: Option<Rect>,
    pub(crate) label_rect: Option<Rect>,
    pub(crate) row_id: Option<egui::Id>,
    /// A click on the row: the selection's (`how`), a plain one, the second of a double-click, or
    /// the slower second click that renames.
    pub(crate) clicked: bool,
    pub(crate) how: Option<How>,
    /// The click is an arrow key's, which moves onto the row: a host whose plain click on a picked
    /// row unpicks it picks it instead.
    pub(crate) keyed: bool,
    pub(crate) double: bool,
    pub(crate) slow_rename: bool,
    pub(crate) secondary: Option<Pos2>,
    pub(crate) fold: bool,
    pub(crate) eye: bool,
    pub(crate) radio: bool,
    pub(crate) action: bool,
    pub(crate) hovered: bool,
    pub(crate) resp: Option<egui::Response>,
    pub(crate) on_control: bool,
    pub(crate) drag_started: bool,
    pub(crate) fold_at: Option<Pos2>,
    pub(crate) eye_at: Option<Pos2>,
    pub(crate) eye_rect: Option<Rect>,
    pub(crate) radio_at: Option<Pos2>,
    /// The trailing actions clicked, by target.
    pub(crate) actions: Vec<String>,
    pub(crate) dropped: Option<Dropped>,
    /// Where rows dragged over the row would land on it.
    pub(crate) drop_zone: Option<Zone>,
}

/// Where a row's name is edited in place.
#[derive(Clone, Copy, Default)]
pub(crate) struct NameAt {
    pub(crate) row_id: Option<egui::Id>,
    pub(crate) rect: Option<Rect>,
    pub(crate) label_rect: Option<Rect>,
}

impl Hit {
    pub(crate) fn name_at(&self) -> NameAt {
        NameAt { row_id: self.row_id, rect: self.rect, label_rect: self.label_rect }
    }

    /// The host data of what was dropped on the row, when it is a `T`.
    fn dropped_as<T: std::any::Any>(&self) -> Option<(&T, Zone, crate::semantic_content::ContentSource)> {
        let dropped = self.dropped.as_ref()?;
        let data = dropped.data.as_ref()?.get::<T>()?;
        Some((data, dropped.zone, crate::semantic_content::content_source(dropped.source)))
    }
}

/// Draw a Browser row through the panel and read its events. A renamable row asks to be renamed
/// (the host's editor, `context_menu`), unless a dialog is open: then a second click picks again.
pub(crate) fn node_row(rows: &mut Rows<'_>, spec: Spec<'_>, mut row: Row<'_>) -> Hit {
    let Spec { key, item, class, drag, drops, accept } = spec;
    let rename = if row.rename && !crate::row_rename::dialog_open(rows.ui()) { panel::Rename::Host } else { panel::Rename::Never };
    if row.tab_color.is_none() {
        row.tab_color = current_tab_color(rows.ui());
    }
    let out = rows.row(panel::Node {
        id: node_id(key),
        key,
        row,
        select: if item { Selectable::Yes(class) } else { Selectable::No },
        rename,
        drag,
        drops,
        menu: panel::NodeMenu::Host,
        accept,
        ..Default::default()
    });
    let mut hit = Hit {
        rect: out.rect,
        label_rect: out.label_rect,
        row_id: out.widget,
        hovered: out.hovered,
        resp: out.response,
        on_control: out.on_control,
        drag_started: out.drag_started,
        fold_at: out.fold_at,
        eye_at: out.eye_at,
        eye_rect: out.eye_rect,
        radio_at: out.radio_at,
        keyed: out.keyed,
        drop_zone: out.drop_zone,
        ..Default::default()
    };
    for event in out.events {
        match event {
            panel::Event::Select { how, .. } => {
                hit.clicked = true;
                hit.how = Some(how);
            }
            panel::Event::Click(_) => hit.clicked = true,
            // The second click of a double-click is a plain click too.
            panel::Event::Open(_) => {
                hit.clicked = true;
                hit.double = true;
                hit.how = item.then_some(How::Only);
            }
            // The slower second click, held back until the double-click delay passed.
            panel::Event::RenameRequested(_) => {
                hit.clicked = true;
                hit.slow_rename = true;
                hit.how = item.then_some(How::Only);
            }
            panel::Event::Fold { .. } => hit.fold = true,
            panel::Event::Eye { .. } => hit.eye = true,
            panel::Event::Activate(_) => hit.radio = true,
            panel::Event::NameAction(_) => hit.action = true,
            panel::Event::Menu { at, .. } => hit.secondary = Some(at),
            panel::Event::Move { zone, source, data, .. } => hit.dropped = Some(Dropped { zone, source, data }),
            panel::Event::Action { action, .. } => hit.actions.push(action),
            panel::Event::Rename { .. } | panel::Event::Revealed(_) | panel::Event::EyeGesture(_) => {}
        }
    }
    hit
}

/// Whether the rows take the keyboard at all: Preferences › Navigation says so, and the app's own
/// name editor, which needs Enter, F2 and the arrows itself, is not open.
fn takes_keyboard(app: &SolveApp) -> bool {
    app.preferences.navigation.browser_arrow_keys && app.menu.rename.is_none()
}

/// Whether Enter opens the row under the keyboard. With a form open (Redefine Sketch Plane's too),
/// Enter is its OK, as after a pick in the view: a row clicked into it is not opened, which would
/// drop the form. A Form tool under way takes Enter the same way.
fn enter_opens(app: &SolveApp) -> bool {
    app.dialog.is_none() && app.tree.redefine.is_none() && !crate::forms_prototype::owns_key(app, egui::Key::Enter)
}

/// The rows (the Browser's, or the History's Bodies and Origin) holding the keyboard in the window
/// `ctx` is drawing: the main window's, or a view window's own panels.
fn keyboard_holder<'a>(app: &'a SolveApp, ctx: &egui::Context) -> Option<&'a panel::BrowserState> {
    if !takes_keyboard(app) || panel::keyboard_elsewhere(ctx) {
        return None;
    }
    let window = ctx.viewport_id();
    app.tree.content.keyboard_in(window).or_else(|| app.panel_runtime.as_ref()?.pop_out_keyboard(window))
}

/// Whether the Browser holds the keyboard in this window, so the arrows are not the view's.
pub(crate) fn has_keyboard(app: &SolveApp, ctx: &egui::Context) -> bool {
    keyboard_holder(app, ctx).is_some()
}

/// Whether `key` is for the Browser alone, whatever modifiers are held: it takes the arrows (Shift
/// extends the selection) and the Enter that opens a row later in the frame, so no view key and no
/// shortcut may act on them too.
pub(crate) fn takes_key(app: &SolveApp, ctx: &egui::Context, key: egui::Key) -> bool {
    use egui::Key;
    match key {
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => has_keyboard(app, ctx),
        Key::Enter => enter_opens(app) && keyboard_holder(app, ctx).is_some_and(|rows| rows.enter_opens_row(ctx)),
        _ => false,
    }
}

/// The Browser's rows for the presentation being drawn, through the panel: in a scroll area
/// (`scroll`) or in `ui`'s own layout, each row's events handled as it is drawn. The rows drawn are
/// recorded for the presentation.
pub(crate) fn present(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    acts: &mut Actions,
    (scroll, shrink): (bool, bool),
    draw: impl FnOnce(&mut SolveApp, &mut Rows<'_>, &mut Actions),
) -> panel::Output {
    let owner = app.tree.content.active_owner();
    let mut state = std::mem::take(&mut app.tree.content.current_mut().browser);
    let style = panel::Style {
        compact: compact_tree(ui),
        eye_left: eye_left(ui),
        indent_guides: app.preferences.browser_indent_guides,
        color_tabs: app.preferences.browser_color_tabs,
    };
    let output = panel::Browser::new(&mut state, style, app.session.uid)
        .presentation(owner.0)
        .active(crate::semantic_content::presented(ui))
        .scroll(scroll)
        .shrink(shrink)
        .events_per_row(true)
        .keyboard(takes_keyboard(app))
        .enter_opens(enter_opens(app))
        .show(ui, |rows| draw(app, rows, acts));
    app.tree.content.current_mut().browser = state;
    crate::semantic_content::record_drawn(ui, &output);
    for event in &output.events {
        if let panel::Event::EyeGesture(gesture) = event {
            crate::semantic_content::eye_gesture(ui, *gesture);
        }
    }
    output
}

/// Whether rows dragged in the panel come from this document.
pub(crate) fn same_document(app: &SolveApp, dragged: &Dragged) -> bool {
    dragged.source.scope == app.session.uid
}

/// A folder's items dragged, as the panel carries them.
fn item_drag(dragged: &Dragged) -> Option<&ItemDrag> {
    dragged.data.as_ref()?.get::<ItemDrag>()
}

/// A placement dragged, as the panel carries it.
fn placement_drag(dragged: &Dragged) -> Option<&PlacementDrag> {
    dragged.data.as_ref()?.get::<PlacementDrag>()
}

/// A click on a selectable row, as the panel read its modifiers: the row alone, toggled, or the
/// rows from the anchor (Shift), added with Ctrl.
///
/// Returns `true` when the click changed ordinary selection, or `false` when it was consumed by
/// an open dialog's body picker or had nothing to select.
fn click_select(app: &mut SolveApp, how: Option<&How>, sel: Option<Sel>) -> bool {
    if let Some(How::Range(ids) | How::RangeAdd(ids)) = how {
        let items: Vec<Sel> = ids.iter().filter_map(|id| app.tree.node_keys.get(id)).filter_map(|key| sel_of_key(key)).collect();
        // Move/Copy (and any open command whose active input takes bodies) gets every body
        // in the range. Otherwise the range is an ordinary selection.
        let names: Vec<String> = items
            .iter()
            .filter_map(|s| match s {
                Sel::Body { name } => Some(name.clone()),
                _ => None,
            })
            .collect();
        if offer_bodies(app, &names, Take::Add) {
            return false;
        }
        let add = matches!(how, Some(How::RangeAdd(_)));
        if !add {
            app.tree.picked_components.clear();
            let_go_of_picks(app);
        }
        let _ = app.run("select.set", json!({ "items": items, "add": add }));
        return true;
    }
    let Some(sel) = sel else { return false };
    if matches!(how, Some(How::Toggle)) {
        if app.session.selection.contains(&sel) {
            let rest: Vec<Sel> = app.session.selection.iter().filter(|x| **x != sel).cloned().collect();
            let _ = app.run("select.set", json!({ "items": rest }));
        } else {
            let _ = app.run("select.set", json!({ "items": [sel], "add": true }));
        }
    } else {
        app.tree.picked_components.clear();
        let_go_of_picks(app);
        let _ = app.run("select.set", json!({ "items": [sel.clone()] }));
        // A sketch's or a feature's row shows its dimensions on the model, as a click on it
        // there does (#6642).
        if let Sel::Feature { .. } = sel {
            crate::feature_dims::clicked(app, Some(&sel), None);
        }
    }
    true
}

/// The joints whose rows these are, in the rows' order: the design's Joints folder keys a row
/// `joint:<id>`, a placement's `<folder>/joint:<id>` ([`TreeState::name_row`]).
pub(crate) fn joints_of_rows(app: &SolveApp, rows: &[NodeId]) -> Vec<u64> {
    let key = |row: &NodeId| app.tree.node_keys.get(row);
    rows.iter().filter_map(key).filter_map(|k| k.rsplit('/').next()?.strip_prefix("joint:")?.parse().ok()).collect()
}

fn sel_of_key(k: &str) -> Option<Sel> {
    if let Some(name) = k.strip_prefix("joint-origin:") {
        return Some(Sel::JointOrigin { name: name.to_string() });
    }
    if let Some((_, id)) = k.rsplit_once("/s:").or_else(|| k.rsplit_once("/f:")) {
        return id.parse().ok().map(|id| Sel::Feature { id });
    }
    if let Some(name) = k.strip_prefix("origin:") {
        return match name {
            "O" => Some(Sel::Vertex { body: String::new(), point: cad_values::Vec3::ZERO }),
            "X" | "Y" | "Z" => Some(Sel::Axis { name: name.to_string(), feature: None }),
            "XY" | "XZ" | "YZ" => Some(Sel::Plane { name: name.to_string(), feature: None }),
            _ => None,
        };
    }
    if let Some((_, item)) = solidcraft_engine::origins::item(k) {
        return match item {
            "O" => Some(Sel::ConstructionPoint { name: k.to_string(), feature: None }),
            "X" | "Y" | "Z" => Some(Sel::Axis { name: k.to_string(), feature: None }),
            "XY" | "XZ" | "YZ" => Some(Sel::Plane { name: k.to_string(), feature: None }),
            _ => None,
        };
    }
    if let Some(p) = k.strip_prefix("o:") {
        let path: Option<Vec<u64>> = p.split('/').map(|id| id.parse().ok()).collect();
        return path.filter(|p| !p.is_empty()).map(|path| Sel::Occurrence { path });
    }
    if let Some(b) = k.strip_prefix("b:") {
        return Some(Sel::Body { name: b.to_string() });
    }
    if let Some(s) = k.strip_prefix("s:").or_else(|| k.strip_prefix("f:")) {
        return s.parse().ok().map(|id| Sel::Feature { id });
    }
    None
}

/// The body a selection item is on: a body, or a face or edge of one (by its name in the
/// world).
pub(crate) fn picked_body(sel: &Sel) -> Option<&str> {
    match sel {
        Sel::Body { name } => Some(name),
        Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body),
        _ => None,
    }
}

/// A pick in the viewport, while the Browser is shown and follows the 3D view ([`follows_view`]):
/// the Browser finds the body or component placement of the last item picked, as Find in Browser
/// does (#3005). A search stays (#1413): an item it found opens in it, and one it didn't leaves
/// the tree as it is. With "Open rows to what is picked in the view" off, the rows stay as they are
/// (#42105): the closed row that holds the pick is marked, and Find in Browser opens it.
pub(crate) fn reveal_pick(app: &mut SolveApp) {
    sync_reveals(app);
    if !app.preferences.browser_open_to_pick || !follows_view(app) || !panel_open(app) {
        return;
    }
    match app.session.selection.last() {
        Some(Sel::Occurrence { path }) if !path.is_empty() => {
            let path = path.clone();
            if app.tree.search.hits().is_none_or(|hits| hits.matches(&path)) {
                find_occurrence_in_tree(app, &path);
            }
        }
        Some(sel) => {
            if let Some(body) = picked_body(sel).map(str::to_string)
                && app.tree.search.hits().is_none_or(|hits| hits.found_body(&body))
            {
                find_in_tree(app, &body);
            }
        }
        None => {}
    }
}

fn remember_reveal_source(app: &mut SolveApp, body: &str) {
    app.tree.reveal_source = crate::open_meshing::session_world(&app.session).body(body).map(|selected| BodyRevealSource {
        body: body.to_owned(),
        session: app.session.uid,
        creator: selected.feature,
    });
}

/// Opens the design row and every placement down to `path` (Find in Timeline).
pub(crate) fn open_path(app: &mut SolveApp, path: &[u64]) {
    set_open(app, "c0", true, true);
    let start_open = rows_start_open(app);
    for depth in 1..=path.len() {
        set_open(app, &occurrence_key(&path[..depth]), start_open, true);
    }
}

/// A placement's own row (`o:1/2`), not a folder under it (`o:1/2/bodies`).
pub(crate) fn is_placement_key(key: &str) -> bool {
    key.strip_prefix("o:").is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit() || b == b'/'))
}

/// Whether a placement's row is open. Placements start closed, so a large assembly opens as a
/// short list (#9274); the "Components start open" preference keeps them open as before, unless
/// the Browser's rows start closed ([`rows_start_open`]).
pub(crate) fn placement_open(app: &SolveApp, key: &str) -> bool {
    !app.tree.collapsed.contains(key) && ((app.preferences.browser_components_open && rows_start_open(app)) || app.tree.expanded.contains(key))
}

/// Is the row with this fold key open? While text is searched every row is, unless it was closed
/// in the search; the tree's own folds come back when the text goes. With only kinds ticked, a row
/// closed in the tree stays closed and the others are open, to show what is listed (#26338).
pub(crate) fn is_open(app: &SolveApp, key: &str, default: bool) -> bool {
    if app.tree.search.typed() {
        return !app.tree.search.closed(key);
    }
    if app.tree.search.on() {
        return !app.tree.collapsed.contains(key);
    }
    fold_open(app, key, default)
}

/// Whether a row is open in the tree's own folds, whatever a search shows. The History, beside the
/// Browser or as the bar, reads its folds here: a search filters the Browser's rows, not the History's.
pub(crate) fn fold_open(app: &SolveApp, key: &str, default: bool) -> bool {
    if is_placement_key(key) {
        return placement_open(app, key);
    }
    if default { !app.tree.collapsed.contains(key) } else { app.tree.expanded.contains(key) }
}

/// Open or close a row in the tree's own folds, whichever way it starts; whether that changed it.
/// Opening it also lifts a close made during a search, so a revealed row shows either way.
fn set_open(app: &mut SolveApp, key: &str, default: bool, open: bool) -> bool {
    let was = fold_open(app, key, default);
    if open {
        app.tree.search.open(key);
        app.tree.collapsed.remove(key);
        app.tree.expanded.insert(key.to_string());
    } else {
        app.tree.collapsed.insert(key.to_string());
        app.tree.expanded.remove(key);
    }
    was != open
}

/// A row opened or closed by hand: the next Find in Browser leaves it as it is. While text is
/// searched it folds in the search only, and the tree's own folds come back when the text goes.
/// With only kinds ticked it folds in the tree's own folds, from what the filtered tree shows.
pub(crate) fn toggle(app: &mut SolveApp, key: &str, default: bool) {
    if app.tree.search.typed() {
        app.tree.search.toggle_closed(key);
        return;
    }
    let open = is_open(app, key, default);
    app.tree.found_rows.retain(|(row, _)| row != key);
    set_open(app, key, default, !open);
}

/// A row opened or closed by hand in the tree's own folds, whatever a search shows: the History's
/// folds, which a search leaves alone. The next Find in Browser leaves it as it is.
pub(crate) fn toggle_fold(app: &mut SolveApp, key: &str, default: bool) {
    app.tree.found_rows.retain(|(row, _)| row != key);
    let open = fold_open(app, key, default);
    set_open(app, key, default, !open);
}

/// Apply Expand All / Expand All Visible / Collapse All to the rows the command listed, whichever
/// way each starts. They count as folded by hand: the next Find in Browser leaves them as they
/// are.
pub fn apply_fold<K: AsRef<str>>(app: &mut SolveApp, open: bool, open_by_default: &[K], closed_by_default: &[K], close: &[K]) {
    // The command sorts each list. Avoid rescanning the entire reply for every
    // row temporarily opened by Find in Browser.
    app.tree.found_rows.retain(|(row, _)| {
        let absent = |keys: &[K]| keys.binary_search_by(|key| key.as_ref().cmp(row.as_str())).is_err();
        absent(open_by_default) && absent(closed_by_default) && absent(close)
    });
    let searching = app.tree.search.typed();
    for key in open_by_default.iter().chain(closed_by_default) {
        let key = key.as_ref();
        set_open(app, key, false, open);
        if !open && searching {
            app.tree.search.close(key);
        }
    }
    for key in close {
        let key = key.as_ref();
        set_open(app, key, false, false);
        if searching {
            app.tree.search.close(key);
        }
    }
}

/// The most the preferences keep of the Browser's folds: the JSON text of the row keys of both
/// sets together, each with its quotes and comma. The web app keeps the preferences in the
/// browser's local storage, which takes about 5 MB for the whole site and refuses a value that
/// does not fit: with it every other setting would stop being saved (#33144). Folds over this
/// size stay as they are while the app runs; they are not saved, so the next start shows the
/// Browser's rows as they start.
pub(crate) const SAVED_FOLD_BYTES: usize = 1 << 20;

/// Whether `keys` are within [`SAVED_FOLD_BYTES`] as JSON, where a quote or backslash takes two
/// characters and a control character up to six.
fn folds_fit<'a>(mut keys: impl Iterator<Item = &'a str>) -> bool {
    let saved = |key: &str| {
        key.bytes().fold(3_usize, |size, byte| {
            size.saturating_add(match byte {
                b'"' | b'\\' => 2,
                0..=0x1f => 6,
                _ => 1,
            })
        })
    };
    keys.try_fold(SAVED_FOLD_BYTES, |left, key| left.checked_sub(saved(key))).is_some()
}

/// The folds the preferences keep, closed rows first: every one, or none when they are over
/// [`SAVED_FOLD_BYTES`], so what is saved is never a part of them. [`folds_from_prefs`] restores
/// by the same rule.
pub(crate) fn saved_folds(app: &SolveApp) -> (&BTreeSet<String>, &BTreeSet<String>) {
    static NONE: BTreeSet<String> = BTreeSet::new();
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let (collapsed, expanded) = (&app.tree.collapsed, &app.tree.expanded);
    if folds_fit(collapsed.iter().chain(expanded).map(String::as_str)) {
        return (collapsed, expanded);
    }
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::warn!(
            "preferences: the Browser's {} folds are over {SAVED_FOLD_BYTES} bytes and are not saved",
            collapsed.len().saturating_add(expanded.len())
        );
    }
    (&NONE, &NONE)
}

/// The folds saved in the preferences `v`, closed rows first. Lists over [`SAVED_FOLD_BYTES`]
/// (an earlier version saved every fold) restore none, as [`saved_folds`] saves none.
pub(crate) fn folds_from_prefs(v: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
    let keys = |list: &str| v.get(list).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    if !folds_fit(keys("browser_collapsed").chain(keys("browser_expanded"))) {
        return Default::default();
    }
    (keys("browser_collapsed").map(str::to_owned).collect(), keys("browser_expanded").map(str::to_owned).collect())
}

/// Everything a frame's rows want done, applied after drawing.
#[derive(Default)]
pub(crate) struct Actions {
    pub(crate) session: Option<u64>,
    menu: Option<(Pos2, Target)>,
    pub(crate) hover_bodies: Vec<String>,
    pub(crate) hovered: bool,
    /// The plane whose row is under the pointer, lit in the view (#6975).
    pub(crate) hover_plane: Option<String>,
    /// The Origin item whose row is under the pointer, shown in the view (#15658).
    pub(crate) hover_origin: Option<String>,
    /// The feature or sketch whose row is under the pointer (#14263).
    pub(crate) hover_feature: Option<u64>,
    pub(crate) hover_joint: Option<u64>,
    drop: Option<(crate::semantic_content::ContentSource, DropAction)>,
    /// What the selection and the 3D view's pointer light in the tree.
    lit: Lit,
}

impl Actions {
    /// The menu a row asked for, taken so it is opened once.
    pub(crate) fn take_menu(&mut self) -> Option<(Pos2, Target)> {
        self.menu.take()
    }

    fn drop_from(&mut self, source: crate::semantic_content::ContentSource, action: DropAction) {
        self.drop = Some((source, action));
    }

    /// A drawing's sheets dropped into a new `order` (every sheet's id), from the drag's `source`.
    pub(crate) fn drop_sheets(&mut self, source: panel::Source, order: Vec<u64>) {
        self.drop_from(crate::semantic_content::content_source(source), DropAction::SheetOrder { order });
    }
}

/// Something in the 3D view with a row in the tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Thing {
    Body(String),
    /// A sketch, by feature id.
    Sketch(u64),
    /// A feature, by feature id.
    Feature(u64),
    /// An origin or construction plane, by name.
    Plane(String),
    /// An origin or construction axis.
    Axis(String),
    /// A construction point.
    Point(String),
}

/// What the tree lights for the selection and the 3D view's pointer: each lit item's row (in
/// the selection colour when selected, the hover colour when under the pointer, with a bar
/// down its left), and a faint bar on each row leading to it.
#[derive(Default)]
struct Lit {
    /// Selected, or part of something selected: a sketch for its curves, points and profiles.
    selected: std::collections::HashSet<Thing>,
    /// Bodies holding a selected face, edge or vertex. Each keeps the faint bar of a row with
    /// something lit inside it, so the tree still shows where the selection is once the pointer
    /// leaves the model (#11547), without lighting the body as if it were selected.
    holding: std::collections::HashSet<Thing>,
    /// Under the pointer in the 3D view.
    hovered: Option<Thing>,
    /// The placements holding a lit body, and the components holding a lit sketch or plane.
    paths: Vec<Vec<u64>>,
    components: Vec<u64>,
    /// The feature of what is under the pointer in the 3D view, and of the face or edge picked
    /// there ([`Lit::features_from_view`]), once worked out this frame.
    from_view: Option<[Option<u64>; 2]>,
}

#[cfg(test)]
thread_local! {
    /// How often the features lit from the 3D view were worked out (the tests count them).
    static FROM_VIEW_WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Lit {
    /// The feature that made what is under the pointer in the 3D view, and the one that made the
    /// face or edge picked there, as the history lights them. Worked out for the first feature row
    /// that asks in a frame: every row and folder looked them up again, the pick naming every face
    /// of its body each time (#14850).
    fn features_from_view(&mut self, app: &SolveApp) -> [Option<u64>; 2] {
        *self.from_view.get_or_insert_with(|| {
            #[cfg(test)]
            FROM_VIEW_WORKED_OUT.with(|n| n.set(n.get() + 1));
            [crate::timeline::hovered_feature(app).or(app.viewport.hover_feature), crate::timeline::picked_feature(app)]
        })
    }

    fn of(app: &mut SolveApp) -> Lit {
        use crate::viewport::Hit;
        let mut selected = std::collections::HashSet::new();
        let mut holding = std::collections::HashSet::new();
        let follows = follows_view(app);
        let (mut paths, mut components) = (Vec::new(), Vec::new());
        // Bodies chosen in an open dialog light up even when the click was in the 3D view,
        // which does not rewrite the browser selection.
        let dialog_picks = app.dialog.as_ref().map(|d| d.items()).unwrap_or_default();
        for s in app.session.selection.iter().chain(&dialog_picks) {
            let thing = match s {
                Sel::Body { name } => Thing::Body(name.clone()),
                // A picked face, edge or vertex lights the feature it belongs to (see
                // `browser::features`), not the whole body as if the body were selected; its body
                // keeps a faint bar. The origin's vertex belongs to no body.
                Sel::Face { body, .. }
                | Sel::CutFace { body, .. }
                | Sel::CutEdge { body, .. }
                | Sel::CutVertex { body, .. }
                | Sel::Edge { body, .. }
                | Sel::Vertex { body, .. } => {
                    if !body.is_empty() {
                        holding.insert(Thing::Body(body.clone()));
                    }
                    continue;
                }
                Sel::Feature { id } => {
                    if app.session.doc.features.iter().any(|f| f.id == *id && matches!(f.kind, FeatureKind::Sketch { .. })) {
                        Thing::Sketch(*id)
                    } else {
                        Thing::Feature(*id)
                    }
                }
                Sel::Profile { sketch, .. }
                | Sel::ExternalSketchCurve { sketch, .. }
                | Sel::ExternalSketchPoint { sketch, .. }
                | Sel::PlacedSketchPoint { sketch, .. } => Thing::Sketch(*sketch),
                Sel::SketchCurve { .. }
                | Sel::SketchPoint { .. }
                | Sel::SketchMidpoint { .. }
                | Sel::SketchConstraint { .. }
                | Sel::SketchPattern { .. } => match app.session.active_sketch {
                    Some(id) => Thing::Sketch(id),
                    None => continue,
                },
                Sel::Plane { name, .. } => Thing::Plane(name.clone()),
                Sel::Axis { name, .. } => Thing::Axis(name.clone()),
                Sel::ConstructionPoint { name, .. } => Thing::Point(name.clone()),
                Sel::Occurrence { path } if !path.is_empty() => {
                    if follows {
                        paths.push(path.clone());
                    }
                    continue;
                }
                Sel::Occurrence { .. } | Sel::Drawing { .. } | Sel::PointCloudPoint { .. } | Sel::JointOrigin { .. } => continue,
            };
            selected.insert(thing);
        }
        let hovered = match &app.viewport.hover {
            Some(
                Hit::Face { body, .. }
                | Hit::CutFace { body, .. }
                | Hit::CutEdge { body, .. }
                | Hit::CutVertex { body, .. }
                | Hit::Edge { body, .. }
                | Hit::Vertex { body, .. },
            ) => Some(Thing::Body(body.clone())),
            Some(
                Hit::SketchPoint { sketch, .. }
                | Hit::PlacedSketchPoint { sketch, .. }
                | Hit::SketchPoint3d { sketch, .. }
                | Hit::SketchMidpoint { sketch, .. }
                | Hit::SketchCurve { sketch, .. }
                | Hit::Profile { sketch, .. },
            ) => Some(Thing::Sketch(*sketch)),
            Some(Hit::Plane { name, .. }) => Some(Thing::Plane(name.clone())),
            Some(Hit::Axis { name, .. }) => Some(Thing::Axis(name.clone())),
            Some(Hit::ConstructionPoint { name, .. }) => Some(Thing::Point(name.clone())),
            Some(Hit::PointCloudPoint { .. }) => None,
            Some(Hit::MemberEnd { .. } | Hit::Centreline { .. } | Hit::PatternOpening { .. } | Hit::TsplineMarker { .. }) => None,
            None => {
                app.viewport
                    .hover_feature
                    .and_then(|id| {
                        app.session.doc.feature(id).map(|f| match &f.kind {
                            FeatureKind::Sketch { .. } => Thing::Sketch(id),
                            FeatureKind::ConstructionPlane { .. } => Thing::Plane(f.name.clone()),
                            FeatureKind::ConstructionAxis { .. } => Thing::Axis(f.name.clone()),
                            FeatureKind::ConstructionPoint { .. } => Thing::Point(f.name.clone()),
                            _ => Thing::Feature(id),
                        })
                    })
                    .or_else(|| {
                        if app.viewport.hover_bodies.len() == 1 { app.viewport.hover_bodies.first().map(|b| Thing::Body(b.clone())) } else { None }
                    })
                    .or_else(|| app.viewport.hover_plane.as_ref().map(|p| Thing::Plane(p.clone())))
            }
        };
        // Unless the Browser follows the 3D view, a body's placement is not looked up for the rows
        // above it (that names every placement again after each edit): only the one Find in
        // Browser found is known, until the selection changes.
        if app.tree.found.as_ref().is_some_and(|found| found.selection != app.session.selection) {
            app.tree.found = None;
        }
        let doc = app.session.doc.clone();
        for thing in selected.iter().chain(&holding).chain(&hovered) {
            match thing {
                Thing::Body(b) if follows => {
                    if let Some(path) = app.tree.model.as_mut().and_then(|model| model.body_path(&app.session, b)) {
                        paths.push(path);
                    }
                }
                Thing::Body(b) => {
                    paths.extend(app.tree.found.as_ref().filter(|found| found.body == *b && !found.path.is_empty()).map(|found| found.path.clone()));
                }
                Thing::Sketch(id) | Thing::Feature(id) => components.extend(doc.features.iter().find(|f| f.id == *id).map(|f| f.component)),
                Thing::Plane(name) | Thing::Axis(name) | Thing::Point(name) => components.extend(
                    doc.features
                        .iter()
                        .find(|f| {
                            f.name == *name
                                && matches!(
                                    f.kind,
                                    FeatureKind::ConstructionPlane { .. }
                                        | FeatureKind::ConstructionAxis { .. }
                                        | FeatureKind::ConstructionPoint { .. }
                                )
                        })
                        .map(|f| f.component),
                ),
            }
        }
        // A body both holding the selection and under the pointer leads to its placement once.
        paths.sort_unstable();
        paths.dedup();
        Lit { selected, holding, hovered, paths, components, from_view: None }
    }

    fn any(&self) -> bool {
        !self.selected.is_empty() || !self.holding.is_empty() || self.hovered.is_some()
    }

    /// Whether `thing` is lit: (selected, under the pointer).
    fn thing(&self, thing: &Thing) -> (bool, bool) {
        (self.selected.contains(thing), self.hovered.as_ref() == Some(thing))
    }

    /// Whether a folder entry is lit: (selected, under the pointer). Its own `selected` (picked
    /// in the tree, or the sketch being edited) counts as selected.
    fn entry(&self, app: &SolveApp, e: &Entry) -> (bool, bool) {
        let (selected, hovered) = self.thing(&e.thing);
        (e.is_selected(app) || selected, hovered)
    }

    /// A folder entry's row: its selection flag and mark. A body holding a selected face, edge or
    /// vertex, itself neither selected nor under the pointer, gets the faint bar.
    fn row(&self, app: &SolveApp, e: &Entry) -> (bool, Mark) {
        match lit_row(self.entry(app, e)) {
            (false, Mark::None) if self.holding.contains(&e.thing) => (false, Mark::Branch),
            row => row,
        }
    }

    /// The mark of a row holding these entries: a faint bar when any of them is lit.
    fn branch<'e>(&self, app: &SolveApp, entries: impl IntoIterator<Item = &'e Entry>) -> Mark {
        if entries.into_iter().any(|e| self.row(app, e) != (false, Mark::None)) { Mark::Branch } else { Mark::None }
    }

    /// The mark of a placement row: a faint bar when a lit body is placed in it or below it, or
    /// a lit sketch or plane belongs to its component or one inside it.
    fn placement(&self, doc: &solidcraft_engine::doc::Document, path: &[u64], component: u64) -> Mark {
        let below = self.paths.iter().any(|p| p.starts_with(path)) || self.components.iter().any(|c| doc.component_within(*c, component));
        if below { Mark::Branch } else { Mark::None }
    }
}

/// A lit row's look: `(selected, under the pointer)` to the row's selection flag and mark.
fn lit_row((selected, hovered): (bool, bool)) -> (bool, Mark) {
    (selected, if selected || hovered { Mark::Here } else { Mark::None })
}

impl Actions {
    fn hover<'a>(&mut self, bodies: impl Iterator<Item = &'a String>) {
        let mut len = 0;
        for body in bodies {
            if let Some(slot) = self.hover_bodies.get_mut(len) {
                if slot != body {
                    slot.clone_from(body);
                }
            } else {
                self.hover_bodies.push(body.clone());
            }
            len += 1;
        }
        self.hover_bodies.truncate(len);
        self.hovered = true;
    }
}

/// Existing Browser content without placement, title or collapse chrome.
pub(crate) fn panel_contents(app: &mut SolveApp, ui: &mut egui::Ui) {
    sync_reveals(app);
    fold_other_components(app);
    // The rows above a hovered or selected body are marked from its placement's path: a large
    // assembly names its placements beside the window, so the first hover never waits for them.
    if follows_view(app) {
        prepare_body_paths_with(app, Some(ui.ctx()));
    }
    let render = crate::render_workspace::active(app);
    if render {
        // Render has its own search, and its tree never filters by this one.
        app.tree.search.clear();
        ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique("sc_compact_tree"), true));
    } else if ui.rect_contains_pointer(ui.max_rect())
        && !ui.ctx().text_edit_focused()
        && ui.input(|i| i.modifiers.command_only() && i.key_pressed(egui::Key::F))
        && crate::keymap::commands_for(app, &crate::keymap::key_name(egui::Key::F, egui::Modifiers::COMMAND)).is_empty()
    {
        // A field being typed in keeps the keyboard, and a command given this key keeps it: the
        // magnifier opens the search then.
        show_search(app);
    }
    if !crate::render_workspace::browser_mode(app, ui) {
        crate::edit_in_place::browser_strip(app, ui);
        browser_rows(app, ui, !holds_compact_history(app));
    }
    if render {
        ui.ctx().data_mut(|data| data.remove::<bool>(egui::Id::unique("sc_compact_tree")));
    }
}

/// "Fold other components on activate": when the active component changes, every placement row
/// that is not on the way down to the active one folds, and the rows down to it open. However the
/// component was made active (its radio, Edit in Place, a command, undo), the Browser sees the
/// change the next time it draws. The first look at a session only remembers what is active, so
/// opening or switching designs leaves the rows as they were.
pub(crate) fn fold_other_components(app: &mut SolveApp) {
    let session = &app.session;
    let unchanged = app.tree.seen_active.as_ref().is_some_and(|(uid, component, path)| {
        *uid == session.uid && *component == session.active_component && *path == session.active_occurrence_path
    });
    if unchanged {
        return;
    }
    let before = app.tree.seen_active.replace((session.uid, session.active_component, session.active_occurrence_path.clone()));
    if !app.preferences.browser_fold_other_components || before.is_none_or(|(uid, ..)| uid != app.session.uid) {
        return;
    }
    let placements = app.session.doc.placements();
    let active = app.session.active_occurrence_path.clone().or_else(|| {
        let component = app.session.active_component;
        (component != 0).then(|| placements.iter().find(|(c, ..)| *c == component).map(|(_, path, _)| path.clone())).flatten()
    });
    for (_, path, _) in &placements {
        if active.as_ref().is_some_and(|active| active.starts_with(path)) {
            continue;
        }
        let key = occurrence_key(path);
        if fold_open(app, &key, true) {
            app.tree.found_rows.retain(|(row, _)| *row != key);
            set_open(app, &key, true, false);
        }
    }
    if let Some(active) = active {
        open_path(app, &active);
    }
}

/// Gives the search's field the keyboard, showing its bar and opening and unfolding the Browser's
/// panel ([`reveal_shared_panel`]).
fn show_search(app: &mut SolveApp) {
    reveal_shared_panel(app, "browser");
    app.tree.search.show();
}

/// The panel header's magnifier: ends the search when its bar is shown, otherwise shows the bar.
pub(crate) fn magnifier(app: &mut SolveApp) {
    if crate::browser_search::bar_shown(app) {
        app.tree.search.clear();
    } else {
        show_search(app);
    }
}

/// The Browser's view options, as on/off rows of its panel's ⋯ menu: (action id, label id, on).
/// Each is a saved setting; all but the last are off by default.
pub(crate) fn menu_toggles(app: &SolveApp) -> Vec<(&'static str, &'static str, bool)> {
    vec![
        ("hide-sketches-folder", "prefs.browser_hide_sketches_folder", app.preferences.browser_hide_sketches_folder),
        ("hide-construction-folder", "prefs.browser_hide_construction_folder", app.preferences.browser_hide_construction_folder),
        ("hide-features-folder", "prefs.browser_hide_features_folder", app.preferences.browser_hide_features_folder),
        ("history-without-folder", "prefs.browser_history_without_folder", app.preferences.browser_history_without_folder),
        ("fold-other-components", "prefs.browser_fold_other_components", app.preferences.browser_fold_other_components),
        ("open-to-pick", "prefs.browser_open_to_pick", app.preferences.browser_open_to_pick),
    ]
}

/// The ⋯ menu's rows that fold the whole tree (#26235): (action id, label id, command).
pub(crate) const MENU_FOLDS: [(&str, &str, &str); 3] = [
    ("expand-all", "cmd.browser_expand_all", "browser.expand_all"),
    ("expand-visible", "cmd.browser_expand_visible", "browser.expand_visible"),
    ("collapse-all", "cmd.browser_collapse_all", "browser.collapse_all"),
];

/// A row of the Browser panel's header or ⋯ menu: the search's magnifier, one of [`MENU_FOLDS`],
/// or one of [`menu_toggles`], which turns its setting over.
pub(crate) fn menu_action(app: &mut SolveApp, action: &str) -> Result<(), String> {
    if let Some((_, _, command)) = MENU_FOLDS.iter().find(|(id, _, _)| *id == action) {
        return app.run(command, json!({})).map(|_| ()).map_err(|e| e.to_string());
    }
    let setting = match action {
        "hide-sketches-folder" => "browser_hide_sketches_folder",
        "hide-construction-folder" => "browser_hide_construction_folder",
        "hide-features-folder" => "browser_hide_features_folder",
        "history-without-folder" => "browser_history_without_folder",
        "fold-other-components" => "browser_fold_other_components",
        "open-to-pick" => "browser_open_to_pick",
        _ => {
            magnifier(app);
            return Ok(());
        }
    };
    let on = menu_toggles(app).iter().any(|(id, _, on)| *id == action && *on);
    crate::prefs::set(app, &json!({ setting: !on })).map(|_| ())
}

/// In the compact layout with the History shown in the Browser, the Browser is the only side panel
/// and holds the whole History, so it fills the window's height instead of hugging its rows (#14566).
/// The panel host still folds it to its header when the user folds it.
pub(crate) fn holds_compact_history(app: &SolveApp) -> bool {
    app.ui.layout == crate::ui_kit::LayoutMode::Docked && app.preferences.history_in_browser && !crate::render_workspace::active(app)
}

fn prepare_model(app: &mut SolveApp) {
    if app.tree.model.as_ref().is_none_or(|model| !model.matches(&app.session))
        && !app.tree.model.as_mut().is_some_and(|model| model.follow_body_rename(&app.session))
    {
        app.tree.model = Some(model::Model::new(&app.session));
    }
}

/// Walk the placements once for this model, so [`placed_body_path`] can answer without `&mut`
/// (the Parts and Components selection modes pick while the view draws).
pub(crate) fn prepare_body_paths(app: &mut SolveApp) {
    prepare_body_paths_with(app, None);
}

/// [`prepare_body_paths`] with the window to wake when a large design's names land: naming a
/// 100-printer assembly's placements took 14 s, so a large design names them on a worker.
pub(crate) fn prepare_body_paths_with(app: &mut SolveApp, ctx: Option<&egui::Context>) {
    prepare_model(app);
    if let Some(model) = app.tree.model.as_mut() {
        model.start_body_paths(&app.session, ctx);
        model.poll_body_paths();
    }
}

/// The placement a placed body (by its world name) belongs to, after [`prepare_body_paths`]; None
/// for a body of the top-level design.
pub(crate) fn placed_body_path(app: &SolveApp, body: &str) -> Option<Vec<u64>> {
    app.tree.model.as_ref().filter(|model| model.matches(&app.session))?.placed_path(body)
}

fn model_placement(app: &mut SolveApp, path: &[u64]) -> Option<std::sync::Arc<solidcraft_engine::occurrences::OccurrencePlacement>> {
    prepare_model(app);
    app.tree.model.as_mut()?.placement(&app.session, path)
}

#[cfg(test)]
fn model_children(app: &SolveApp, component: u64) -> Vec<u64> {
    match app.tree.model.as_ref().filter(|model| model.matches(&app.session)) {
        Some(model) => model.children.get(&component).cloned().unwrap_or_default(),
        None => app.session.doc.occurrences.iter().filter(|o| o.parent == component).map(|o| o.id).collect(),
    }
}

fn model_body_indices(app: &SolveApp, component: u64) -> Vec<usize> {
    match app.tree.model.as_ref().filter(|model| model.matches(&app.session)) {
        Some(model) => model.bodies.get(&component).cloned().unwrap_or_default(),
        None => {
            let state = app.session.model.state();
            app.session.doc.model_body_components(&state).into_iter().enumerate().filter_map(|(i, owner)| (owner == component).then_some(i)).collect()
        }
    }
}

fn model_feature_indices(app: &SolveApp, component: u64, sketches: bool) -> Vec<usize> {
    match app.tree.model.as_ref().filter(|model| model.matches(&app.session)) {
        Some(model) => (if sketches { &model.sketches } else { &model.planes }).get(&component).cloned().unwrap_or_default(),
        None => app
            .session
            .doc
            .features
            .iter()
            .take(app.session.doc.marker.unwrap_or(app.session.doc.features.len()))
            .enumerate()
            .filter_map(|(i, f)| {
                let kind = if sketches { matches!(f.kind, FeatureKind::Sketch { .. }) } else { f.kind.is_construction() };
                (f.component == component && kind).then_some(i)
            })
            .collect(),
    }
}

/// The design's Origin, Bodies and Construction rows as the browser draws them (a click picks
/// for an open dialog as there), for the design tree over the view while a dialog holds the left
/// column (`dialog_tree`, #6710).
/// `shrink_height` hugs the rows; otherwise they take the whole height they're given.
fn browser_rows(app: &mut SolveApp, ui: &mut egui::Ui, shrink_height: bool) {
    crate::semantic_content::show(
        app,
        ui,
        crate::semantic_content::ContentOwner::BROWSER,
        crate::semantic_content::ContentRequest::Browser { shrink_height },
    );
}

fn rows_scrolling(app: &mut SolveApp, ui: &mut egui::Ui, acts: &mut Actions, shrink_height: bool) {
    if crate::drawing_workspace::active(app) {
        let top = ui.cursor().top();
        let inset = egui::Margin::symmetric(Tokens::get().space_8 as i8, 0);
        let output = egui::Frame::NONE
            .inner_margin(inset)
            .show(ui, |ui| {
                present(app, ui, acts, (true, shrink_height), |app, rows, acts| {
                    crate::drawing_workspace::browser::show(app, rows, acts);
                })
            })
            .inner;
        crate::panel_runtime::report_content_extent(ui, top, output.content_height, true);
        return;
    }
    prepare_model(app);
    if crate::browser_search::bar_shown(app) && !crate::browser_search::in_header(ui.ctx()) {
        // The field is in the panel's header, in the title's place (#1634); a Browser grouped with
        // other panels has tabs there, so the field is the first row under them.
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), crate::ui_kit::row_height() + Tokens::get().space_8), Sense::hover());
        crate::browser_search::field_row(app, ui, rect);
    }
    if app.tree.search.on() {
        // Under the header and never scrolled with the rows, but clipped to the card's height, so it
        // folds away with the card as the rows do.
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt("browser_search_results")
            .max_height(ui.available_height())
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .scroll_source(egui::scroll_area::ScrollSource::NONE)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| crate::browser_search::results(app, ui));
        if app.tree.search.hits().is_some_and(|h| h.total() == 0) {
            // No rows are drawn, so no click outside them would hand the keyboard back.
            app.tree.content.current_mut().browser.release_keyboard();
            return;
        }
    }
    let mut cache = app.tree.cache.take().unwrap_or_default();
    cache.prepare(app);
    let top = ui.cursor().top();
    // The rows are the kit panel's (#15942), with the panel's own search off: this search is the
    // engine's (`browser_find`, also `browser.find`), and the rows leave out what it doesn't list
    // before they reach the panel, so a search costs only the rows it shows.
    // The card may animate all the way down to its header: the panel's scroll area shrinks to none.
    let output = present(app, ui, acts, (true, shrink_height), |app, rows, acts| {
        if crate::render_workspace::active(app) {
            crate::render_workspace::scene::sections(app, rows);
            if !crate::render_workspace::scene::objects(app, rows, &mut acts.hover_bodies, &mut acts.hovered) {
                component_rows(app, rows, 0, 1, acts, &mut cache);
            }
            crate::render_workspace::scene::output(app, rows);
        } else {
            component_rows(app, rows, 0, 0, acts, &mut cache);
        }
    });
    crate::panel_runtime::report_content_extent(ui, top, output.content_height, true);
    app.tree.cache = Some(cache);
}

/// Existing semantic rows, reusable by either presentation without a panel host.
pub(crate) fn render_content(app: &mut SolveApp, ui: &mut egui::Ui, request: crate::semantic_content::ContentRequest) -> Actions {
    crate::semantic_content::ensure_session(app, ui.ctx());
    if follows_view(app) {
        prepare_body_paths_with(app, Some(ui.ctx()));
    }
    let mut acts = Actions { session: Some(app.session.uid), lit: Lit::of(app), ..Default::default() };
    match request {
        crate::semantic_content::ContentRequest::Browser { shrink_height } => rows_scrolling(app, ui, &mut acts, shrink_height),
        // History's rows are never filtered by the Browser's search.
        crate::semantic_content::ContentRequest::ActiveBodiesOrigin => unsearched(app, |app| active_bodies_origin(app, ui, &mut acts)),
    }
    acts
}

/// `draw` with the Browser's search set aside, for rows outside the Browser that it never filters.
fn unsearched(app: &mut SolveApp, draw: impl FnOnce(&mut SolveApp)) {
    let search = std::mem::take(&mut app.tree.search);
    draw(app);
    app.tree.search = search;
}

/// History's optional prefix shares the Browser's cache, folds, row renderers and commands.
pub(crate) fn history_rows(app: &mut SolveApp, ui: &mut egui::Ui) {
    crate::semantic_content::show(
        app,
        ui,
        crate::semantic_content::ContentOwner::HISTORY,
        crate::semantic_content::ContentRequest::ActiveBodiesOrigin,
    );
}

fn active_bodies_origin(app: &mut SolveApp, ui: &mut egui::Ui, acts: &mut Actions) {
    prepare_model(app);
    let component = app.session.active_component;
    let path = (component != 0)
        .then(|| app.session.active_occurrence_path.clone().unwrap_or_else(|| app.session.doc.first_path(component)))
        .filter(|path| !path.is_empty());
    // The Bodies folder as the browser draws it for that component or placement (`browser_cache`).
    let mut cache = app.tree.cache.take().unwrap_or_default();
    cache.prepare(app);
    let bodies = cache.folder(app, component, path.as_deref(), "bodies");
    app.tree.cache = Some(cache);
    // In the History's own layout, with no scroll area of their own.
    present(app, ui, acts, (false, true), |app, rows, acts| {
        folder_rows_at(app, rows, component, path.as_deref(), "bodies", 0, acts, &bodies);
        origin_rows(app, rows, 0, acts);
    });
}

pub(crate) fn apply_content_actions(app: &mut SolveApp, acts: Actions) {
    if acts.session != Some(app.session.uid) {
        return;
    }
    if let Some((_, d)) = acts.drop.filter(|(source, _)| crate::semantic_content::source_present(app, *source)) {
        // The target may have consumed a payload before its source's absence was known.
        // Commit only after all owners have reported, using the payload's original source.
        apply_drop(app, d);
    }
    if let Some((at, target)) = acts.menu {
        crate::context_menu::open_for(app, at, target);
    }
}

pub(crate) fn cancel_content_drag(ctx: &egui::Context, session: u64) {
    panel::cancel_drag(ctx, session);
}

/// App-owned editor lifecycle; these windows do not depend on any tree being presented.
pub(crate) fn editors(app: &mut SolveApp, ui: &mut egui::Ui) {
    crate::browser_prompts::capture_prompt(app, ui.ctx());
    crate::browser_canvas::panel(app, ui.ctx());
    point_clouds::panel(app, ui.ctx());
    crate::sketch_attachment_ui::panel(app, ui.ctx());
}

/// History's prefix must neither open ancestors nor acknowledge a Browser reveal.
fn body_reveal(app: &SolveApp) -> Option<&str> {
    app.tree.content.browser_presentation().then_some(app.tree.reveal.as_deref()).flatten()
}

/// History's prefix must neither open ancestors nor acknowledge a Browser placement reveal.
fn occurrence_reveal(app: &SolveApp) -> Option<&[u64]> {
    app.tree.content.browser_presentation().then_some(app.tree.reveal_occurrence.as_deref()).flatten()
}

/// The construction row Find in Browser scrolls to, while the Browser shows its own rows.
fn construction_reveal(app: &SolveApp) -> Option<u64> {
    app.tree.content.browser_presentation().then_some(app.tree.reveal_construction).flatten()
}

/// A hidden or collapsed presentation retains its request. Removed targets expire here.
pub(crate) fn prune_reveals(app: &mut SolveApp) {
    sync_reveals(app);
    if let Some(body) = app.tree.reveal.as_ref() {
        let world = crate::open_meshing::session_world(&app.session);
        let source = app.tree.reveal_source.as_ref().filter(|source| source.body == *body);
        let removed = source.is_some_and(|source| source.session != app.session.uid || app.session.doc.feature(source.creator).is_none());
        let evaluated = match source {
            Some(source) => app.session.doc.features.iter().enumerate().any(|(index, feature)| {
                feature.id == source.creator && !feature.suppressed && app.session.doc.marker.is_none_or(|marker| index < marker)
            }),
            None => app.session.doc.marker.is_none() && !app.session.doc.features.iter().any(|feature| feature.suppressed),
        };
        // A refused feature can temporarily remove a body from evaluation too. Its pending
        // reveal remains useful when the feature is repaired.
        let healthy =
            app.session.model.results.iter().all(|result| result.error.is_none()) && crate::open_meshing::placement_error(&app.session).is_none();
        if world.body(body).is_none() && (removed || (evaluated && healthy)) {
            app.tree.reveal = None;
            app.tree.reveal_source = None;
        }
    } else {
        app.tree.reveal_source = None;
    }
    if app.tree.reveal_occurrence.as_ref().is_some_and(|path| path.is_empty() || app.session.doc.placement_frame(path).is_err()) {
        app.tree.reveal_occurrence = None;
    }
    if app.tree.reveal_feature.as_ref().is_some_and(|target| app.session.doc.feature(target.id).is_none()) {
        app.tree.reveal_feature = None;
    }
    if app.tree.timeline_reveal.is_some_and(|id| app.session.doc.feature(id).is_none()) {
        app.tree.timeline_reveal = None;
    }
    if app.tree.reveal_construction.is_some_and(|id| app.session.doc.feature(id).is_none()) {
        app.tree.reveal_construction = None;
    }
}

fn component_name(app: &SolveApp, id: u64) -> String {
    if id == 0 {
        // The design's top row names it the way its tab does: after the file (#7267).
        return crate::documents::tab_name(app, &app.session);
    }
    let doc = &app.session.doc;
    let name = doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
    let n = doc.occurrences.iter().filter(|o| o.component == id).count();
    let name = if n > 1 { format!("{name} ({n} instances)") } else { format!("{name}:1") };
    crate::dialogs_part_size::browser_label(app, id, &name)
}

fn document_colour([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn component_colour_at(app: &SolveApp, pos: usize) -> Option<Color32> {
    let c = app.session.doc.components.get(pos)?;
    let rgb = match c.identification_color {
        Some(rgb) => rgb,
        None if app.session.colored_components.is_some() => {
            solidcraft_engine::doc::component_color::automatic_color(c.identification_color_index.unwrap_or(pos as u64))
        }
        None => return None,
    };
    Some(document_colour(rgb))
}

/// The identification colour a component's rows are marked with (#16677): the colour it was
/// given, or, while Component Colors is on, the automatic colour the 3D view tints its bodies
/// with. None for the design row and for a component left on its automatic colour while the
/// switch is off. The row draws it as a bar down its left edge, left of every control it has, so
/// it marks the row without crowding the select button, the icon or the name; the appearance
/// swatch the Render workspace draws in place of the icon keeps its own slot.
fn component_colour_bar(app: &SolveApp, component: u64) -> Option<Color32> {
    if component == 0 || crate::render_workspace::active(app) {
        return None;
    }
    if let Some(pos) = app.session.doc.components.iter().position(|c| c.id == component) {
        return component_colour_at(app, pos);
    }
    app.session.colored_components.as_ref().map(|_| document_colour(solidcraft_engine::doc::component_color::automatic_color(0)))
}

/// Theme-tuned colour for a component and its nested Browser rows' vertical colour tab (#27671):
/// explicit component identification colours and automatic Component Colors take priority,
/// otherwise each component cycles through the theme's `library_highlights` palette (orange,
/// green, purple, blue, red).
fn component_tab_color(app: &SolveApp, cache: &cache::Cache, component: u64) -> Option<Color32> {
    if !app.preferences.browser_color_tabs || crate::render_workspace::active(app) {
        return None;
    }
    let pos = (component != 0).then(|| cache.component_index(component)).flatten();
    if let Some(pos) = pos {
        if let Some(colour) = component_colour_at(app, pos) {
            return Some(colour);
        }
    } else if component != 0 && app.session.colored_components.is_some() {
        return Some(document_colour(solidcraft_engine::doc::component_color::automatic_color(0)));
    }
    let highlights = solidcraft_theme::Tokens::get().library_highlights;
    const ORDER: [usize; 5] = [1, 2, 4, 3, 0];
    let slot = if component == 0 { 0 } else { pos.map_or(1, |i| i + 1) };
    Some(highlights[ORDER[slot % ORDER.len()]])
}

fn current_tab_color(ui: &egui::Ui) -> Option<Color32> {
    ui.ctx().data(|d| d.get_temp::<Option<Color32>>(egui::Id::unique("sc_tree_tab_color")).flatten())
}

fn set_tab_color(rows: &mut Rows<'_>, colour: Option<Color32>) -> Option<Color32> {
    let key = egui::Id::unique("sc_tree_tab_color");
    let ctx = rows.ui().ctx().clone();
    let prev = ctx.data(|d| d.get_temp::<Option<Color32>>(key).flatten());
    ctx.data_mut(|d| d.insert_temp(key, colour));
    prev
}

fn component_rows(app: &mut SolveApp, rows: &mut Rows<'_>, id: u64, depth: usize, acts: &mut Actions, cache: &mut cache::Cache) {
    let mut root = std::mem::take(&mut cache.root);
    cache.prepare_order(app, &[], &mut root);
    let prev = set_tab_color(rows, component_tab_color(app, cache, id));
    component_rows_inner(app, rows, id, depth, acts, cache, &mut root);
    set_tab_color(rows, prev);
    cache.root = root;
}

fn component_rows_inner(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    id: u64,
    depth: usize,
    acts: &mut Actions,
    cache: &mut cache::Cache,
    root: &mut cache::Node,
) {
    if id == 0 && crate::render_workspace::active(app) {
        let Some(slot) = root.folders.first_mut() else { return };
        let data = slot.get_or_insert_with(|| cache.folder(app, id, None, "bodies"));
        folder_rows_at(app, rows, id, None, "bodies", depth.saturating_sub(1), acts, data);
        component_level(app, rows, id, None, root, None, depth, false, acts, cache);
        return;
    }
    let key = &root.key;
    let open = is_open(app, key, true);
    let active = app.session.active_component == id;
    let bodies = &cache.root_bodies;
    let visible = id == 0 || bodies.is_empty() || bodies.iter().any(|b| !app.session.visibility.hidden_bodies.contains(b));
    let faded = crate::viewport::outside_work(app, crate::viewport::WorkItem::Component(id));
    let name = &root.name;
    let link = app.tree.links.get(id).cloned();
    let badges: &[&str] = if root.grounded { &["pin"] } else { &[] };
    let appearance = crate::render_workspace::scene::decoration(app, bodies);
    // A search never matches the design itself: it is the matches' parent, dimmed.
    let searching = app.tree.search.on();
    let colour_bar = component_colour_bar(app, id);
    let design = (id == 0).then(|| crate::i18n::tr_design_name(name));
    let row = Row {
        depth,
        fold: Some(open),
        eye: (id != 0).then_some(visible),
        icon: "component",
        label: name,
        name: true,
        shown: design.as_deref(),
        rename: true,
        selected: app.tree.picked_components.contains(&id),
        dim: faded || searching,
        radio: Some(active),
        badges,
        icon_badge: link.as_ref().map(|link| link.icon_badge()),
        swatch: appearance.swatch,
        colour_bar,
        secondary: &appearance.name,
        count: &appearance.count,
        // The design holds everything the tree lists.
        mark: if id == 0 && (acts.lit.any() || !acts.lit.paths.is_empty()) { Mark::Branch } else { Mark::None },
        status: cache.defects.get(&id).map(|_| Status::Warning),
        status_tip: cache.defects.get(&id),
        ..Default::default()
    };
    // Bodies and sketches dropped on a component move into it; a placement dropped on it moves
    // into it (the design row: out to the design), or out of its component group when already here.
    let accept = |d: &Dragged, zone: Zone| {
        zone == Zone::Into
            && same_document(app, d)
            && (item_drag(d).is_some_and(|d| {
                (d.folder == "components" && d.comp == id && !d.groups.is_empty())
                    || (d.comp != id && d.folder != "construction" && d.folder != "components" && d.groups.is_empty())
            }) || placement_drag(d).is_some_and(|d| occurrence_can_land(app, d, id) || grouped_children_of(app, d, id).is_some()))
    };
    let spec = Spec {
        key,
        item: true,
        class: class::COMPONENT,
        drops: panel::Drops { before: false, into: true, after: false },
        accept: Some(&accept),
        ..Default::default()
    };
    let r = node_row(rows, spec, row);
    if let (Some(resp), Some(link)) = (&r.resp, &link) {
        resp.clone().backing_on_hover_ui(|ui| {
            ui.label(link.tooltip());
        });
    }
    if r.fold {
        toggle(app, key, true);
    }
    if r.radio {
        let _ = app.run("component.activate", json!({ "component": id }));
    }
    if r.eye {
        let bodies = selected_component_bodies(app, id);
        if !bodies.is_empty() {
            let show = selected_eye_visible(rows.ui().ctx(), bodies.iter().all(|b| app.session.visibility.hidden_bodies.contains(b)));
            let _ = app.run("browser.visibility", json!({"items": bodies, "visible": show}));
        }
    }
    // With a dialog open a second click picks again: the dialog takes the component's bodies.
    let rename_here = r.slow_rename && app.dialog.is_none();
    if r.clicked && !r.double && !rename_here {
        // The dialog's pick is offered only when it can take bodies: building the component's body
        // list is every body of the design for the design row, which stalled the click on a large
        // assembly (56,100 names, and a world lookup each, for nothing).
        // An arrow key moves the Browser's selection: it never hands bodies to the dialog.
        let took = !r.keyed && dialog_takes_bodies(app) && {
            let names = bodies_of_component(app, id);
            offer_bodies(app, &names, Take::Toggle)
        };
        if !took {
            // A key picks the row alone, Cmd/Ctrl held or not, as the Browser's selection moves.
            let ctrl = !r.keyed && rows.ui().input(|i| i.modifiers.command || i.modifiers.ctrl);
            if !ctrl {
                app.tree.picked_components.clear();
                let_go_of_picks(app);
                let _ = app.run("select.clear", json!({}));
            }
            if app.tree.picked_components.contains(&id) {
                app.tree.picked_components.retain(|c| *c != id);
            } else {
                app.tree.picked_components.push(id);
            }
        }
    }
    if rename_here {
        start_inline_rename(app, crate::context_menu::RenameWhat::Component(id), r.name_at());
    } else if r.double {
        if app.session.doc.parts.contains_key(&id) {
            crate::dialogs_part_size::open(app, id);
        } else {
            crate::edit_in_place::double_click_component(app, json!({ "component": id }));
        }
    }
    inline_rename(app, rows.ui(), r.name_at(), name);
    if r.hovered {
        acts.hover(bodies.iter());
    }
    if let Some(p) = r.secondary {
        acts.menu = Some((p, Target::Component { id }));
    }
    if let Some((d, _, source)) = r.dropped_as::<ItemDrag>() {
        if d.folder == "components" && d.comp == id {
            acts.drop_from(
                source,
                DropAction::Order {
                    comp: id,
                    folder: "components",
                    keys: d.keys.clone(),
                    groups: d.groups.clone(),
                    order: order_before(&root.component_top_order, &d.entries(), None),
                },
            );
        } else {
            acts.drop_from(source, DropAction::Component { to: id, folder: d.folder, keys: d.keys.clone(), path: None });
        }
    } else if let Some((d, _, source)) = r.dropped_as::<PlacementDrag>() {
        if let Some(ids) = grouped_children_of(app, d, id) {
            let keys: Vec<String> = ids.iter().map(u64::to_string).collect();
            acts.drop_from(source, DropAction::Move { comp: id, folder: "components", keys, groups: Vec::new(), group: None, before: None });
        } else {
            acts.drop_from(source, DropAction::Reparent { paths: d.paths.clone(), parent: id, parent_path: Vec::new() });
        }
    }
    if !open {
        return;
    }
    let d = depth + 1;
    let render = crate::render_workspace::active(app);
    if id == 0 && !render {
        // The design's joints head the tree: in a hybrid design part and assembly features share
        // one history, so the folder can't sit between them.
        acts.hover_joint = crate::dialogs_assembly::browser_joints(app, rows, d);
        if !searching {
            crate::dialogs_assembly::browser_routes(app, rows, d);
            let prev = set_tab_color(rows, None);
            doc_settings(app, rows, d);
            named_view_rows(app, rows, d, acts);
            named_selection_rows(app, rows, d, acts);
            exploded_view_rows(app, rows, d, acts);
            set_tab_color(rows, prev);
            origin_rows(app, rows, d, acts);
        }
        canvas_rows(app, rows, d, acts);
        if !searching {
            point_clouds::rows(app, rows, d, acts);
            analysis_rows(app, rows, d, acts);
        }
        weld_rows(app, rows, d, acts);
        light_hovered_weld(app, acts);
    }
    for (slot, folder) in root.folders.iter_mut().zip(["bodies", "sketches", "construction"]) {
        if render && folder != "bodies" {
            continue;
        }
        let data = slot.get_or_insert_with(|| cache.folder(app, id, None, folder));
        folder_rows_at(app, rows, id, None, folder, d, acts, data);
    }
    if !render {
        features::rows(app, rows, id, &[], d, acts);
        if let Some(menu) = crate::model_annotations::browser_rows(app, rows, id, d, acts) {
            acts.menu = Some(menu);
        }
        light_hovered_weld(app, acts);
    }
    component_level(app, rows, id, None, root, None, d, false, acts, cache);
}

/// Placements in one folder, or the loose placements at this level of the assembly.
#[derive(Clone, Copy)]
struct PlacementList {
    comp: u64,
    group: Option<ObjectId>,
    by_name: bool,
}

impl PlacementList {
    fn contains(self, doc: &solidcraft_engine::doc::Document, key: &str) -> bool {
        doc.group_of_item(self.comp, "components", key).map(|g| g.id) == self.group
    }

    /// Called after checking the drag is from this component. The panel tries Into
    /// if Before is refused. A refused reorder must not reparent the part instead.
    /// This guard lives for one row hit test, so a direct drop in the middle still works.
    fn drop_guard(self) -> impl Fn(&solidcraft_engine::doc::Document, &Dragged, Zone) -> bool {
        let blocked = std::cell::Cell::new(false);
        move |doc, d, zone| {
            if self.by_name
                && zone == Zone::Before
                && let Some(d) = placement_drag(d)
                && d.paths.iter().all(|p| p.last().is_some_and(|id| self.contains(doc, &id.to_string())))
            {
                blocked.set(true);
            }
            !blocked.get()
        }
    }

    fn drop_parts(
        self,
        doc: &solidcraft_engine::doc::Document,
        ids: &[u64],
        top: &[BrowserEntry],
        before: Option<BrowserEntry>,
    ) -> Option<DropAction> {
        let mut keys = displayed_placement_keys(doc, self.comp, ids, top);
        let before = if self.by_name {
            // In a mixed selection only move parts that actually change lists.
            keys.retain(|key| !self.contains(doc, key));
            if keys.is_empty() {
                return None;
            }
            None
        } else {
            before
        };
        if self.group.is_none() && !self.by_name {
            let dragged: Vec<_> = keys.iter().map(|k| BrowserEntry::item(k)).collect();
            let order = order_before(top, &dragged, before.as_ref());
            Some(DropAction::Order { comp: self.comp, folder: "components", keys, groups: Vec::new(), order })
        } else {
            Some(DropAction::Move { comp: self.comp, folder: "components", keys, groups: Vec::new(), group: self.group, before })
        }
    }
}

/// Draw a component's placed children and `"components"` browser groups at `depth`, recursing
/// into nested groups (just as `folder_level` does for `bodies`, `sketches` and `construction`).
#[allow(clippy::too_many_arguments)]
fn component_level(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    parent_comp: u64,
    parent_path: Option<&[u64]>,
    node: &cache::Node,
    folder: Option<&cache::ComponentGroup>,
    depth: usize,
    faded: bool,
    acts: &mut Actions,
    cache: &mut cache::Cache,
) {
    let start_open = rows_start_open(app);
    let searching = app.tree.search.on();
    let at = parent_path.unwrap_or(&[]);
    let prefix = node.key.as_str();
    let top = node.component_top_order.as_slice();
    let holder = folder.map(|g| g.id);
    let list = PlacementList { comp: parent_comp, group: holder, by_name: node.view.by_name() };
    let manual = folder.map_or(&node.component_rows, |g| &g.rows);
    // The last row but for the dragged ones, which take no drop: nothing else of the level comes after it, so
    // it takes a drop after it as well (#44529). Not where the rows are listed by name: a part's name
    // decides its place there.
    let dragged = egui::DragAndDrop::payload::<Dragged>(rows.ui().ctx());
    let stays = |row: &cache::ComponentRow| {
        dragged.as_ref().is_none_or(|d| {
            !d.ids.contains(&match row {
                cache::ComponentRow::Placement(path) => node_id(&occurrence_key(path)),
                cache::ComponentRow::Group(g) => node_id(&g.key),
            })
        })
    };
    let end = if list.by_name { None } else { node.display_rows(folder).enumerate().filter(|(_, row)| stays(row)).last().map(|(i, _)| i) };
    for (i, (row, slot)) in node.display_rows(folder).zip(manual).enumerate() {
        let last = end == Some(i);
        let group = match row {
            cache::ComponentRow::Placement(child_path) => {
                occurrence_rows(app, rows, list, child_path, depth, last, top, slot, acts, cache);
                continue;
            }
            cache::ComponentRow::Group(g) => g,
        };
        let (id, gkey) = (group.id, &group.key);
        let group_matches = app.tree.search.hits().is_some_and(|h| h.group(at, "components", id));
        let has_match_inside =
            app.tree.search.hits().is_none_or(|h| group.any_placement(&|p| h.lists(p)) || group.any_group(&|gid| h.group(at, "components", gid)));
        if searching && !group_matches && !has_match_inside {
            continue;
        }
        let gopen = is_open(app, gkey, start_open);
        let gshown = !app.session.folder_hidden(gkey);
        let group_faded = faded || !gshown;
        let label = group.label.as_str();
        let emphasis = app.tree.search.hits().filter(|_| group_matches).and_then(|h| h.span(label));
        let count = group.count.to_string();
        let level_of = app.session.doc.group_level(id);
        let fits = |d: &ItemDrag, parent_level: usize| {
            let doc = &app.session.doc;
            d.groups.iter().all(|g| !doc.group_within(id, *g) && parent_level + doc.group_height(*g) <= solidcraft_engine::doc::MAX_GROUP_NESTING)
        };
        let guard = list.drop_guard();
        let accept = |d: &Dragged, zone: Zone| {
            same_document(app, d)
                && (item_drag(d).is_some_and(|d| {
                    d.comp == parent_comp && d.folder == "components" && fits(d, if zone == Zone::Into { level_of } else { level_of - 1 })
                }) || placement_drag(d).is_some_and(|d| placements_of_parent(app, d, parent_comp).is_some()))
                && guard(&app.session.doc, d, zone)
        };
        let branch_lit =
            (acts.lit.any() || !acts.lit.paths.is_empty()) && group.any_placement(&|p| acts.lit.paths.iter().any(|lp| lp.starts_with(p)));
        let r = node_row(
            rows,
            Spec {
                key: gkey,
                drag: (!searching).then_some(DRAG_ITEMS),
                drops: panel::Drops { before: true, into: true, after: last },
                accept: Some(&accept),
                ..Default::default()
            },
            Row {
                depth,
                fold: (!searching || has_match_inside).then_some(gopen),
                eye: Some(gshown),
                icon: "folder",
                label,
                name: true,
                rename: true,
                dim: group_faded || (searching && !group_matches),
                count: &count,
                emphasis,
                mark: if branch_lit { Mark::Branch } else { Mark::None },
                ..Default::default()
            },
        );
        if let Some(rect) = r.rect {
            crate::scenario::publish_handle(&format!("row:group:{id}"), rect.center());
        }
        if r.drag_started {
            rows.drag_with(
                vec![node_id(gkey)],
                Some(Payload::new(ItemDrag { comp: parent_comp, folder: "components", keys: Vec::new(), groups: vec![id] })),
            );
        }
        if r.slow_rename && app.dialog.is_none() {
            start_inline_rename(app, crate::context_menu::RenameWhat::Group(id), r.name_at());
        } else if r.fold {
            toggle(app, gkey, start_open);
        } else if r.clicked {
            let took = dialog_takes_bodies(app) && {
                let mut names = Vec::new();
                for p in group.placements() {
                    names.extend(app.session.occurrence_bodies(p, true).unwrap_or_default());
                }
                offer_bodies(app, &names, Take::Toggle)
            };
            if !took {
                pick_folder(app, gkey);
                toggle(app, gkey, start_open);
            }
        }
        inline_rename(app, rows.ui(), r.name_at(), &group.label);
        if r.eye {
            if rows.ui().input(|i| i.modifiers.alt) {
                toggle_group_contents(app, id, prefix);
            } else {
                toggle_folder(app, gkey);
            }
        }
        if r.hovered {
            let mut names = Vec::new();
            for p in group.placements() {
                names.extend(app.session.occurrence_bodies(p, true).unwrap_or_default());
            }
            acts.hover(names.iter());
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::Group { id, scope: prefix.to_owned() }));
        }
        // After the last row: before nothing, so at the end.
        let before = r.dropped.as_ref().filter(|d| d.zone != Zone::After).map(|_| BrowserEntry::Group(id));
        if let Some((d, zone, source)) = r.dropped_as::<ItemDrag>() {
            acts.drop_from(
                source,
                match (zone, holder) {
                    (Zone::Into, _) => DropAction::Move {
                        comp: parent_comp,
                        folder: "components",
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                        group: Some(id),
                        before: None,
                    },
                    (Zone::Before | Zone::After, Some(h)) => DropAction::Move {
                        comp: parent_comp,
                        folder: "components",
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                        group: Some(h),
                        before,
                    },
                    (Zone::Before | Zone::After, None) => DropAction::Order {
                        comp: parent_comp,
                        folder: "components",
                        order: order_before(top, &d.entries(), before.as_ref()),
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                    },
                },
            );
        } else if let Some((d, zone, source)) = r.dropped_as::<PlacementDrag>()
            && let Some(ids) = placements_of_parent(app, d, parent_comp)
        {
            let (destination, anchor) = match zone {
                Zone::Into => (PlacementList { group: Some(id), ..list }, None),
                Zone::Before | Zone::After => (list, before),
            };
            if let Some(action) = destination.drop_parts(&app.session.doc, &ids, top, anchor) {
                acts.drop_from(source, action);
            }
        }
        if gopen && (!searching || has_match_inside) {
            component_level(app, rows, parent_comp, parent_path, node, Some(group), depth + 1, group_faded, acts, cache);
        }
        if gopen && r.drop_zone == Some(Zone::After) {
            rows.drop_line();
        }
    }
}

fn occurrence_key(path: &[u64]) -> String {
    use std::fmt::Write;
    let mut key = String::from("o:");
    for (i, id) in path.iter().enumerate() {
        if i != 0 {
            key.push('/');
        }
        let _ = write!(key, "{id}");
    }
    key
}

/// Show a placement's row closed: a pasted (or moved) component arrives folded, whatever a row
/// at that path showed before.
pub(crate) fn close_placement(app: &mut SolveApp, path: &[u64]) {
    app.tree.close_row(&occurrence_key(path));
}

/// A placement, rather than a component definition: repeated child IDs remain distinct
/// because their complete paths are the selection and row identity.
#[allow(clippy::too_many_arguments)]
fn occurrence_rows(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    list: PlacementList,
    path: &[u64],
    depth: usize,
    last: bool,
    top: &[BrowserEntry],
    slot: &cache::ComponentRow,
    acts: &mut Actions,
    cache: &mut cache::Cache,
) {
    // Own this cached row while drawing: children can populate the cache without copying it.
    let Some((path, mut placement)) = cache.take_occurrence(app, path) else { return };
    let prev = (app.preferences.browser_color_tabs
        && app.tree.search.hits().is_none_or(|h| h.lists(&path))
        && (rows.next_visible() || is_open(app, &placement.key, true)))
    .then(|| set_tab_color(rows, component_tab_color(app, cache, placement.component)));
    occurrence_rows_inner(app, rows, list, &path, depth, last, top, slot, acts, cache, &mut placement);
    if let Some(prev) = prev {
        set_tab_color(rows, prev);
    }
    cache.occurrences.insert(path, placement);
}

/// What only paints a placement's row (#28118): its appearance in the Render workspace, its
/// component's colour bar, and whether it was cut (a cut component has a dashed outline until
/// Paste moves it).
///
/// They are worked out for a row `on_screen` only, so the rows of a long assembly scrolled out of
/// view no longer each walk the components, the cut placements and, in Render, every body's look,
/// at every frame. The rows drawn are the same: the panel takes an off-screen row's place without
/// painting it (`tree_row` returns before it reads the swatch, the colour bar, the face count, the
/// secondary text or the cut flag), and `on_screen` is the very test it makes, on the same rect:
/// nothing is laid out between the two and a placement row has no subtitle to change its height.
/// A search is the one reader of an off-screen row: it matches the secondary text, which is the
/// appearance's name, so `searching` keeps the appearance. In Render the placement's bodies are
/// still remembered for its hover, on screen or not, as they were.
fn placement_paint(
    app: &SolveApp,
    path: &[u64],
    component: u64,
    hover_bodies: &mut Option<Vec<String>>,
    on_screen: bool,
    searching: bool,
) -> (crate::render_workspace::scene::Decoration, Option<Color32>, bool) {
    let appearance = if crate::render_workspace::active(app) {
        let bodies = hover_bodies.get_or_insert_with(|| app.session.occurrence_bodies(path, true).unwrap_or_default());
        if on_screen || searching {
            #[cfg(test)]
            count_placement_row(|work| work.decorated += 1);
            crate::render_workspace::scene::decoration(app, bodies)
        } else {
            crate::render_workspace::scene::Decoration::default()
        }
    } else {
        crate::render_workspace::scene::Decoration::default()
    };
    if !on_screen {
        return (appearance, None, false);
    }
    #[cfg(test)]
    count_placement_row(|work| work.painted += 1);
    let colour_bar = component_colour_bar(app, component);
    let cut = app.cut.placements.iter().any(|p| p.as_slice() == path);
    (appearance, colour_bar, cut)
}

/// The placement rows emitted, and how many had their paint worked out (#28118), for tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlacementRowWork {
    /// Placement rows emitted, on screen or not.
    pub(crate) rows: usize,
    /// Rows whose colour bar and cut outline were worked out.
    pub(crate) painted: usize,
    /// Rows whose Render appearance was worked out.
    pub(crate) decorated: usize,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLACEMENT_ROW_WORK: std::cell::Cell<PlacementRowWork> =
        const { std::cell::Cell::new(PlacementRowWork { rows: 0, painted: 0, decorated: 0 }) };
}

#[cfg(test)]
fn count_placement_row(add: impl FnOnce(&mut PlacementRowWork)) {
    PLACEMENT_ROW_WORK.with(|cell| {
        let mut work = cell.get();
        add(&mut work);
        cell.set(work);
    });
}

/// Draws the Browser row of one placement and acts on what was done to it (fold, eye, activate,
/// select, drag, drop, menu), then, when it is open, the rows below it: its folders, features,
/// joints and the placements inside it. `placement` is its cached row, which `occurrence_rows`
/// holds out of the cache meanwhile.
#[allow(clippy::too_many_arguments)]
fn occurrence_rows_inner(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    list: PlacementList,
    path: &[u64],
    depth: usize,
    last: bool,
    top: &[BrowserEntry],
    slot: &cache::ComponentRow,
    acts: &mut Actions,
    cache: &mut cache::Cache,
    placement: &mut cache::Node,
) {
    // A search lists the placements that match, and dimmed, those that hold a match.
    let (listed, matches, folds) = app.tree.search.hits().map_or((true, true, true), |h| (h.lists(path), h.matches(path), h.holds(path)));
    if !listed {
        return;
    }
    let key = &placement.key;
    let open = is_open(app, key, true);
    let on_screen = rows.next_visible();
    let active = app.session.active_occurrence_path.as_deref() == Some(path)
        || (app.session.active_occurrence_path.is_none() && app.session.active_component == placement.component && placement.first);
    let visible = !on_screen || app.session.occurrence_visible(path);
    let own_visible = !on_screen || !app.session.occurrence_hidden(path);
    let selected = on_screen
        && (app.session.selection.iter().any(|s| matches!(s, Sel::Occurrence { path: selected } if selected == path))
            || crate::dialogs_move::picked(app, &Sel::Occurrence { path: path.to_vec() }));
    let faded = crate::viewport::outside_work(app, crate::viewport::WorkItem::Placement(path));
    let link = app.tree.links.get(placement.component).cloned();
    // A placement a linked design made is locked where that design has it. A top-level placement
    // that can still move shows the free badge where a grounded one shows its pin (#33827).
    let free =
        if path.len() == 1 && on_screen { crate::joint_symbols::free_placements(&app.session).get(&placement.occurrence).copied() } else { None };
    // A kept placement doesn't move on its own either, so it shows only its lock.
    let free = free.filter(|_| !placement.kept);
    let badges: &[&str] = match (placement.grounded, placement.kept, free.is_some()) {
        (true, true, _) => &["pin", "lock"],
        (true, false, _) => &["pin"],
        (false, true, _) => &["lock"],
        (false, false, true) => &["free"],
        (false, false, false) => &[],
    };
    let emphasis = app.tree.search.hits().filter(|_| matches).and_then(|h| h.span(&placement.label));
    app.tree.remember(key);
    #[cfg(test)]
    count_placement_row(|work| work.rows += 1);
    let (appearance, colour_bar, cut) =
        placement_paint(app, path, placement.component, &mut placement.hover_bodies, on_screen, rows.searching().is_some());
    // A catalogue part adds its configuration after the placement name. Keep the instance
    // number visible even when the Browser is too narrow for the name itself (#32770).
    let keep_name_end = app.session.doc.parts.get(&placement.component).and_then(|part| {
        let name = placement.name.as_str();
        let (base, number) = name.rsplit_once(':')?;
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let start = base.rfind(part.size.trim()).unwrap_or(base.len());
        Some((name, name.get(start..)?))
    });
    let row = Row {
        depth,
        fold: folds.then_some(open),
        eye: Some(own_visible),
        icon: "component",
        label: &placement.label,
        keep_name_end,
        swatch: appearance.swatch,
        colour_bar,
        secondary: &appearance.name,
        count: &appearance.count,
        name: true,
        rename: true,
        selected,
        // A disabled placement (or one inside it) is greyed, as it is drawn see-through.
        dim: faded || !visible || !matches || !app.session.occurrence_enabled(path),
        cut,
        radio: Some(active),
        badges,
        icon_badge: link.as_ref().map(|link| link.icon_badge()),
        emphasis,
        mark: if selected { Mark::Here } else { acts.lit.placement(&app.session.doc, path, placement.component) },
        status: cache.defects.get(&placement.component).map(|_| Status::Warning),
        status_tip: cache.defects.get(&placement.component),
        ..Default::default()
    };
    // The top of a sibling's row puts the dragged placement before it, and the bottom of the last
    // one's row puts it after that one and all it holds. The rest of the row, and
    // any other row, moves the placement into this row's component. Bodies and sketches dropped on
    // it move into its component.
    let (component, occurrence) = (placement.component, placement.occurrence);
    let (parent_comp, holder) = (list.comp, list.group);
    let guard = list.drop_guard();
    let holder_level = holder.map_or(0, |h| app.session.doc.group_level(h));
    let accept = |d: &Dragged, zone: Zone| {
        same_document(app, d)
            && match zone {
                Zone::Before | Zone::After => {
                    placement_drag(d).is_some_and(|d| occurrence_sibling(app, d, occurrence).is_some())
                        || item_drag(d).is_some_and(|d| {
                            d.folder == "components"
                                && d.comp == parent_comp
                                && !d.groups.is_empty()
                                && d.groups.iter().all(|g| {
                                    holder.is_none_or(|h| !app.session.doc.group_within(h, *g))
                                        && holder_level + app.session.doc.group_height(*g) <= solidcraft_engine::doc::MAX_GROUP_NESTING
                                })
                        })
                }
                Zone::Into => {
                    item_drag(d).is_some_and(|d| {
                        (d.folder == "components" && d.comp == component && !d.groups.is_empty())
                            || (d.comp != component && d.folder != "construction" && d.folder != "components" && d.groups.is_empty())
                    }) || placement_drag(d)
                        .is_some_and(|d| occurrence_can_land(app, d, component) || grouped_children_of(app, d, component).is_some())
                }
            }
            && guard(&app.session.doc, d, zone)
    };
    let r = node_row(
        rows,
        Spec {
            key,
            item: true,
            class: class::MODEL,
            drag: Some(DRAG_PLACEMENTS),
            drops: panel::Drops { before: true, into: true, after: last },
            accept: Some(&accept),
        },
        row,
    );
    if occurrence_reveal(app).is_some_and(|target| target == path)
        && let Some(rect) = r.rect
        && crate::semantic_content::scroll_acknowledged(rows.ui(), rect)
    {
        app.tree.reveal_occurrence = None;
    }
    if let Some(rect) = r.rect.filter(|_| r.resp.is_some()) {
        crate::semantic_content::record_occurrence(rows.ui(), (path.to_vec(), placement.name.clone(), rect, open));
        // Near the row's end, clear of an eye there.
        let end = r.eye_at.filter(|e| e.x > rect.center().x).map_or(rect.right() - 12.0, |e| e.x - 24.0);
        crate::scenario::publish_handle(&format!("row:occurrence:{}", key.trim_start_matches("o:")), pos2(end, rect.center().y));
        for (control, at) in [("fold", r.fold_at), ("eye", r.eye_at), ("activate", r.radio_at)] {
            if let Some(at) = at {
                crate::scenario::publish_handle(&format!("{control}:occurrence:{}", key.trim_start_matches("o:")), at);
            }
        }
    }
    if let Some(resp) = &r.resp {
        let inherited = if own_visible && !visible { "\nHidden by a parent placement. Show the parent to reveal this instance." } else { "" };
        resp.clone().backing_on_hover_ui(|ui| {
            ui.label(&placement.tooltip);
            if let Some(link) = &link {
                ui.label(link.tooltip());
            }
            if let Some(left) = free {
                ui.label(tr!("browser.placement_free", count = &left.to_string()));
            }
            if !inherited.is_empty() {
                ui.label(inherited.trim_start());
            }
        });
    }
    if r.drag_started {
        let mut paths = selected_occurrence_paths(app, path);
        paths.sort_unstable();
        // A selected ancestor carries its whole subtree. Keep only the first path in each subtree.
        paths.dedup_by(|next, previous| next.starts_with(previous));
        let ids = paths.iter().map(|p| node_id(&occurrence_key(p))).collect();
        rows.drag_with(ids, Some(Payload::new(PlacementDrag { paths })));
    }
    if r.fold {
        toggle(app, key, true);
    }
    if r.eye {
        // Ctrl/Command-click isolates just this occurrence; a plain click retains
        // the newer multi-selection visibility behaviour.
        let isolate = rows.ui().input(|i| i.modifiers.ctrl || i.modifiers.command);
        if isolate {
            let _ = app.run("browser.visibility", json!({"visible": true, "paths": [path], "isolate": true}));
        } else {
            let paths = selected_occurrence_paths(app, path);
            let show = selected_eye_visible(rows.ui().ctx(), paths.iter().all(|p| app.session.occurrence_hidden(p)));
            let _ = app.run("browser.visibility", json!({"visible": show, "paths": paths}));
        }
    }
    let takes_components = app.dialog.as_ref().is_some_and(|d| d.takes_components() || crate::pick_frame::takes(d, crate::selection::OCCURRENCES));
    let params = json!({"component": placement.component, "occurrence": placement.occurrence, "path": path});
    let takes_components = takes_components || app.dialog.as_ref().is_some_and(crate::dialogs_align::cumulative::picking_frame);
    if r.radio {
        let _ = app.run("component.activate", params);
    } else if r.double && !takes_components && !app.session.doc.parts.contains_key(&placement.component) {
        crate::edit_in_place::double_click_component(app, params);
    }
    if r.double && !takes_components && app.session.doc.parts.contains_key(&placement.component) {
        crate::dialogs_part_size::open(app, placement.component);
    }
    let rename_here = r.slow_rename && app.dialog.is_none();
    if r.clicked && (takes_components || crate::dialogs_move::picks_components(app)) {
        if let Some(mut d) = app.dialog.take() {
            d.pick(&app.session, Sel::Occurrence { path: path.to_vec() });
            app.dialog = Some(d);
        }
    } else if r.clicked && !r.double && !rename_here {
        let names = app.session.occurrence_bodies(path, true).unwrap_or_default();
        let offered = crate::dialogs_assembly::row_picks_bodies(app, path, &names, |app, bodies, add| {
            offer_bodies(app, bodies, if add { Take::Add } else { Take::Toggle })
        });
        if !offered && click_select(app, r.how.as_ref(), Some(Sel::Occurrence { path: path.to_vec() })) {
            release_dialog_value_focus(app, rows.ui().ctx());
        }
    }
    if rename_here {
        let what = crate::context_menu::placement_rename(app, placement.component, placement.occurrence);
        start_inline_rename(app, what, r.name_at());
    }
    inline_rename(app, rows.ui(), r.name_at(), &placement.label);
    if r.hovered {
        let bodies = placement.hover_bodies.get_or_insert_with(|| app.session.occurrence_bodies(path, true).unwrap_or_default());
        acts.hover(bodies.iter());
    }
    if let Some(p) = r.secondary {
        if !selected {
            let_go_of_picks(app);
            app.tree.picked_components.clear();
            let _ = app.run("select.set", json!({"items": [Sel::Occurrence { path: path.to_vec() }]}));
        }
        acts.menu = Some((p, Target::Occurrence { path: path.to_vec() }));
    }
    if let Some((d, zone, source)) = r.dropped_as::<ItemDrag>() {
        if d.folder == "components" {
            // A folder dropped above this row belongs before its visible slot.
            // Keep the underlying manual order for the other placements and copies.
            let before = (zone != Zone::After).then(|| BrowserEntry::item(&placement_order::drop_target(slot, occurrence).to_string()));
            acts.drop_from(
                source,
                match (zone, holder) {
                    (Zone::Into, _) => DropAction::Order {
                        comp: component,
                        folder: "components",
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                        order: order_before(&placement.component_top_order, &d.entries(), None),
                    },
                    (Zone::Before | Zone::After, Some(h)) => DropAction::Move {
                        comp: parent_comp,
                        folder: "components",
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                        group: Some(h),
                        before,
                    },
                    (Zone::Before | Zone::After, None) => DropAction::Order {
                        comp: parent_comp,
                        folder: "components",
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                        order: order_before(top, &d.entries(), before.as_ref()),
                    },
                },
            );
        } else {
            acts.drop_from(
                source,
                DropAction::Component { to: placement.component, folder: d.folder, keys: d.keys.clone(), path: Some(path.to_vec()) },
            );
        }
    } else if let Some((d, zone, source)) = r.dropped_as::<PlacementDrag>() {
        match (zone, occurrence_sibling(app, d, placement.occurrence)) {
            (Zone::Before | Zone::After, Some((_, dragged))) => {
                let before = (zone != Zone::After).then(|| BrowserEntry::item(&placement.occurrence.to_string()));
                if let Some(action) = list.drop_parts(&app.session.doc, &dragged, top, before) {
                    acts.drop_from(source, action);
                }
            }
            (Zone::Into, _) => {
                if let Some(ids) = grouped_children_of(app, d, component) {
                    let keys: Vec<String> = ids.iter().map(u64::to_string).collect();
                    acts.drop_from(
                        source,
                        DropAction::Move { comp: component, folder: "components", keys, groups: Vec::new(), group: None, before: None },
                    );
                } else {
                    acts.drop_from(source, DropAction::Reparent { paths: d.paths.clone(), parent: component, parent_path: path.to_vec() });
                }
            }
            (Zone::Before | Zone::After, None) => {}
        }
    }
    if !open || !folds {
        return;
    }
    let render = crate::render_workspace::active(app);
    if !render {
        // The joints that attach this placement come first, above its Origin (#9130).
        if let Some(joint) = crate::dialogs_assembly::component_joints(app, rows, path, key, depth + 1) {
            acts.hover_joint = Some(joint);
        }
        // Then a subassembly's own joints, those between the parts inside it.
        if let Some(joint) = crate::dialogs_assembly::assembly_joints(app, rows, path, placement.component, key, depth + 1) {
            acts.hover_joint = Some(joint);
        }
        origin_rows_at(app, rows, depth + 1, acts, path);
    }
    for (slot, folder) in placement.folders.iter_mut().zip(["bodies", "sketches", "construction"]) {
        if render && folder != "bodies" {
            continue;
        }
        let data = slot.get_or_insert_with(|| cache.folder(app, placement.component, Some(path), folder));
        folder_rows_at(app, rows, placement.component, Some(path), folder, depth + 1, acts, data);
    }
    if !render {
        features::rows(app, rows, placement.component, path, depth + 1, acts);
    }
    if path.len() < 64 {
        cache.prepare_order(app, path, placement);
        let child_faded = !visible;
        component_level(app, rows, placement.component, Some(path), placement, None, depth + 1, child_faded, acts, cache);
    }
    if r.drop_zone == Some(Zone::After) {
        rows.drop_line();
    }
}

/// The Document Settings group. A second click on an entry closes the window it opened, the way
/// that window's own × does (#4150).
fn doc_settings(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize) {
    let key = "docsettings";
    let open = is_open(app, key, false);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), icon: "settings", label: "Document Settings", ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, false);
    }
    if !open {
        return;
    }
    let units = format!("Units: {}", app.session.doc.units);
    let r =
        node_row(rows, Spec { key: "units", ..Default::default() }, Row { depth: depth + 1, icon: "settings", label: &units, ..Default::default() });
    if let Some(p) = r.secondary {
        crate::context_menu::open_for(app, p, Target::Units);
    } else if r.clicked
        && let Some(rect) = r.rect
    {
        crate::context_menu::toggle_for(app, rect, rect.left_bottom(), Target::Units);
    }
    // one standard for every weld of the design (W42)
    if solidcraft_engine::find_command("weld.standard").is_some() {
        let label = tr!("ui.weld.standard");
        let r = node_row(
            rows,
            Spec { key: "weld_standard", ..Default::default() },
            Row { depth: depth + 1, icon: "settings", label, ..Default::default() },
        );
        if let Some(p) = r.secondary {
            crate::context_menu::open_for(app, p, Target::WeldStandard);
        } else if r.clicked
            && let Some(rect) = r.rect
        {
            crate::context_menu::toggle_for(app, rect, rect.left_bottom(), Target::WeldStandard);
        }
    }
    let prec = format!(
        "Precision: {} {}, {}°",
        crate::prefs::show_mm_bare(app, 0.0),
        crate::prefs::unit_scale(&app.session.doc.units).1,
        format_args!("{:.*}", usize::from(app.preferences.angle_decimals), 0.0)
    );
    if node_row(rows, Spec { key: "precision", ..Default::default() }, Row { depth: depth + 1, icon: "settings", label: &prec, ..Default::default() })
        .clicked
    {
        if app.prefs_window.shell.open {
            crate::prefs_window::close(app, true);
        } else {
            app.prefs_window.shell.open = true;
        }
    }
    // "Certify geometry": a click turns it over; the row says whether it is on.
    let certify = app.session.doc.certify_geometry;
    let label = if certify { tr!("browser.certify_geometry_on") } else { tr!("browser.certify_geometry_off") };
    let tip = tr!("browser.certify_geometry_tip");
    if node_row(
        rows,
        Spec { key: "certify_geometry", ..Default::default() },
        Row { depth: depth + 1, icon: "settings", label, tip: Some(tip), ..Default::default() },
    )
    .clicked
        && let Err(e) = app.run("document.certify_geometry", json!({ "on": !certify }))
    {
        app.set_status(e, true);
    }
    let params = format!("Parameters ({})", app.session.doc.params.len());
    if node_row(rows, Spec { key: "params", ..Default::default() }, Row { depth: depth + 1, icon: "params", label: &params, ..Default::default() })
        .clicked
    {
        if app.params.is_some() {
            app.params = None;
        } else {
            app.start("parameters.change");
        }
    }
    if node_row(
        rows,
        Spec { key: "design_properties", ..Default::default() },
        Row { depth: depth + 1, icon: "settings", label: "Design Properties", ..Default::default() },
    )
    .clicked
    {
        if app.design_properties.as_ref().is_some_and(|d| !d.edits_component()) {
            app.design_properties = None;
        } else {
            app.start("document.metadata");
        }
    }
}

/// The origin point, axes and planes, as `(key, icon, thing lit for it)`.
fn origin_things() -> [(&'static str, &'static str, Option<Thing>); 7] {
    let (point, axis, plane) =
        (|k: &str| Some(Thing::Point(k.into())), |k: &str| Some(Thing::Axis(k.into())), |k: &str| Some(Thing::Plane(k.into())));
    [
        ("O", "point", point("O")),
        ("X", "axis", axis("X")),
        ("Y", "axis", axis("Y")),
        ("Z", "axis", axis("Z")),
        ("XY", "plane", plane("XY")),
        ("XZ", "plane", plane("XZ")),
        ("YZ", "plane", plane("YZ")),
    ]
}

/// The Origin folder's rows for a placement, as the Browser lists them: the O point, the
/// X/Y/Z axes and the XY/XZ/YZ planes at the placement's own origin, each with its own eye
/// and selection reuse. The design's own Origin is the `id == 0` case and keeps its bare
/// names (#7313).
fn origin_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    origin_rows_at(app, rows, depth, acts, &[]);
}

/// The Origin rows of one component placement, under its row: [`origin_rows`] keyed by the
/// complete occurrence path, so repeated and nested placements each get their own folder
fn origin_rows_at(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions, path: &[u64]) {
    // A search never looks at the Origin rows, the design's or a placement's, so it lists none of them.
    if app.tree.search.on() {
        return;
    }
    let component = !path.is_empty();
    let folder = solidcraft_engine::origins::folder(path);
    let key = if component { folder.as_str() } else { "origin" };
    let shown = if component { !app.session.folder_hidden(key) } else { app.origin_shown() };
    let faded = !shown || (component && !app.session.occurrence_visible(path));
    let open = is_open(app, key, false);
    let lit = |thing: &Option<Thing>| thing.as_ref().map_or((false, false), |t| acts.lit.thing(t));
    let items: Vec<_> = origin_things()
        .into_iter()
        .map(|(k, icon, thing)| {
            let name = if component { solidcraft_engine::origins::key(path, k) } else { k.into() };
            let thing = if component {
                Some(match icon {
                    "plane" => Thing::Plane(name.clone()),
                    "axis" => Thing::Axis(name.clone()),
                    _ => Thing::Point(name.clone()),
                })
            } else {
                thing
            };
            (k, name, icon, thing)
        })
        .collect();
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            eye: Some(shown),
            icon: "origin",
            label: "Origin",
            handle: component.then_some(key),
            dim: faded,
            mark: if items.iter().any(|(_, _, _, thing)| lit(thing) != (false, false)) { Mark::Branch } else { Mark::None },
            ..Default::default()
        },
    );
    if r.clicked && !r.fold {
        // The clicked Origin row is what V shows or hides, as for a folder (#14554).
        pick_folder(app, key);
    }
    if r.fold || r.clicked {
        toggle(app, key, false);
        if component && r.clicked {
            pick_folder(app, key);
        }
    }
    if r.eye {
        if component {
            toggle_folder(app, key);
        } else {
            app.set_origin_shown(!shown);
        }
    }
    if let Some(p) = r.secondary {
        let target = if component {
            Target::Folder {
                component: app.session.occurrence_placement(path).map_or(0, |p| p.component),
                folder: "origin".into(),
                scope: solidcraft_engine::Session::folder_scope(path),
            }
        } else {
            Target::Origin
        };
        acts.menu = Some((p, target));
    }
    if !open {
        return;
    }
    for (k, name, icon, thing) in items {
        // An origin plane by the name the preferences give it; its key stays the id.
        let label = app.preferences.origin_plane_names.facing(&app.cam).label(k);
        let visible = !app.session.visibility.hidden_origin.contains(&name);
        let sel = match icon {
            "plane" => Some(Sel::Plane { name: name.clone(), feature: None }),
            "axis" => Some(Sel::Axis { name: name.clone(), feature: None }),
            _ if component => Some(Sel::ConstructionPoint { name: name.clone(), feature: None }),
            _ => Some(Sel::Vertex { body: String::new(), point: cad_values::Vec3::ZERO }),
        };
        let (selected, mark) = lit_row(lit(&thing));
        let item_key = if component { name.clone() } else { format!("origin:{name}") };
        let r = node_row(
            rows,
            Spec { key: &item_key, item: true, ..Default::default() },
            // Faded when hidden itself or with the whole Origin. A renamed plane's label is already
            // in the interface's language (`name`).
            Row {
                depth: depth + 1,
                eye: Some(visible),
                icon,
                label,
                handle: Some(name.as_str()),
                name: label != k,
                selected,
                dim: !visible || faded,
                mark,
                ..Default::default()
            },
        );
        if r.eye {
            // Through the command, so the Origin row's eye is an undo step (#2219).
            let _ = app.run("browser.visibility", json!({ "items": [&name], "visible": !visible }));
        }
        if let Some(p) = r.secondary {
            let target = match icon {
                "plane" => Some(Target::OriginPlane { name: name.clone() }),
                "axis" => Some(Target::OriginAxis { name: name.clone() }),
                "point" => Some(Target::OriginPoint { name: name.clone() }),
                _ => None,
            };
            if let Some(target) = target {
                acts.menu = Some((p, target));
            }
        }
        // A plane row lights its plane. With the preference on, any Origin row also names its
        // item as an Origin row's, so the view shows it, hidden or not, even where a feature has
        // the same name (#15658). The view draws it; nothing here changes visibility.
        if r.hovered && icon == "plane" {
            acts.hover_plane = Some(name.clone());
        }
        if r.hovered && app.preferences.browser_hover_shows_origin {
            acts.hover_origin = Some(name.clone());
        }
        if r.clicked {
            if app.dialog.is_some() {
                if let Some(x) = sel {
                    pick_from_browser(app, x, r.how.as_ref());
                }
            } else if !(r.double && icon == "plane" && crate::dialogs::sketch_on_double_click(app, &name)) {
                let _ = click_select(app, r.how.as_ref(), sel);
            }
        }
    }
}

/// A named joint origin is selected by name, independently of any body or joint of the same name.
pub(crate) fn joint_origin_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, names: Vec<String>) {
    for name in names {
        let key = format!("joint-origin:{name}");
        app.tree.remember(&key);
        let visible = app.session.joint_origin_visible(&name);
        // The Joints folder of the subassembly it sits on hides it too, not only the design's.
        let hidden = crate::dialogs_assembly::joint_eye_note(app.session.joint_origin_folders_shown(&name));
        let sel = Sel::JointOrigin { name: name.clone() };
        let selected = app.session.selection.contains(&sel);
        let r = node_row(
            rows,
            Spec { key: &key, item: true, ..Default::default() },
            Row {
                depth,
                eye: Some(visible),
                icon: "joint_origin",
                label: &name,
                name: true,
                selected,
                dim: !visible || hidden.is_some(),
                eye_note: hidden.as_deref().filter(|_| visible),
                emphasis: app.tree.search.hits().and_then(|h| h.span(&name)),
                ..Default::default()
            },
        );
        if r.clicked
            && !r.eye
            && let Some(d) = app.dialog.as_mut().filter(|d| crate::dialogs_move::coordinates::pick_active(d))
        {
            d.pick(&app.session, sel);
            continue;
        }
        if r.eye {
            let _ = app.run("browser.visibility", json!({"joints":[{"origin":name}], "visible":!visible}));
        } else if r.clicked
            && let Some(d) = app.dialog.as_mut().filter(|d| crate::pick_frame::takes(d, crate::selection::JOINT_ORIGINS))
        {
            d.pick(&app.session, sel);
        } else if r.clicked || (r.secondary.is_some() && !selected) {
            if r.clicked
                && let Some(d) = app.dialog.as_mut().filter(|d| crate::dialogs_align::cumulative::picking_frame(d))
            {
                d.pick(&app.session, sel);
                continue;
            }
            if !matches!(r.how, Some(How::Toggle | How::RangeAdd(_))) {
                app.tree.picked_canvases.clear();
                app.tree.picked_joints.clear();
                app.tree.picked_links.clear();
                app.tree.picked_components.clear();
                app.tree.picked_timeline_groups.clear();
                app.tree.timeline_anchor = None;
            }
            if click_select(app, r.how.as_ref(), Some(sel)) {
                release_dialog_value_focus(app, rows.ui().ctx());
            }
        }
        if let Some(at) = r.secondary {
            crate::context_menu::open_for(app, at, Target::JointOrigin { name });
        }
    }
}

/// The standard views listed under Named Views: (label, view).
pub const STANDARD_VIEWS: [(&str, &str); 4] = [("Top", "top"), ("Front", "front"), ("Right", "right"), ("Home", "home")];

/// Named Views: the standard views, then the design's saved cameras. A double-click restores
/// one (animated); a slower second click renames a saved view.
fn named_view_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    let key = "namedviews";
    let open = is_open(app, key, false);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), icon: "folder", label: "Named Views", ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, false);
    }
    if let Some(p) = r.secondary {
        acts.menu = Some((p, Target::NamedViews));
    }
    if !open {
        return;
    }
    for (label, view) in STANDARD_VIEWS {
        let view_key = format!("stdview:{view}");
        let r = node_row(rows, Spec { key: &view_key, ..Default::default() }, Row { depth: depth + 1, icon: "home", label, ..Default::default() });
        if r.double {
            app.animate_view(view);
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::NamedView { name: label.to_string() }));
        }
    }
    let names: Vec<String> = app.session.doc.named_views.iter().map(|v| v.name.clone()).collect();
    for name in names {
        let view_key = format!("view:{name}");
        let r = node_row(
            rows,
            Spec { key: &view_key, item: true, class: class::VIEW, ..Default::default() },
            Row { depth: depth + 1, icon: "perspective", label: &name, name: true, rename: true, ..Default::default() },
        );
        if r.slow_rename {
            start_inline_rename(app, crate::context_menu::RenameWhat::View(name.clone()), r.name_at());
        } else if r.double {
            restore_view(app, &name);
        } else if r.clicked {
            app.tree.picked_named = Some(crate::context_menu::RenameWhat::View(name.clone()));
        }
        inline_rename(app, rows.ui(), r.name_at(), &name);
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::NamedView { name }));
        }
    }
}

/// The Named Selections folder (#18716): each selection kept in the design, with buttons that
/// select its items again and that replace them with the current selection. Drawn only while
/// the design has one, so designs without any look as they did.
fn named_selection_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    if app.session.doc.named_selections.is_empty() {
        return;
    }
    let key = "namedselections";
    let open = is_open(app, key, true);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), icon: "folder", label: solidcraft_ui_text::tr("ui.named_selections"), ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, true);
    }
    if !open {
        return;
    }
    let select = solidcraft_ui_text::tr("ui.named_selection_select");
    let update = solidcraft_ui_text::tr("ui.named_selection_update");
    let names: Vec<String> = app.session.doc.named_selections.iter().map(|x| x.name.clone()).collect();
    for (i, name) in names.into_iter().enumerate() {
        let row_key = format!("namedselection:{i}");
        let (select_target, update_target) = (format!("{row_key}:select"), format!("{row_key}:update"));
        let actions = [
            crate::ui_kit::TreeAction { icon: "select", hover_only: false, label: select, reason: None, target: &select_target },
            crate::ui_kit::TreeAction { icon: "refresh", hover_only: false, label: update, reason: None, target: &update_target },
        ];
        let r = node_row(
            rows,
            Spec { key: &row_key, ..Default::default() },
            Row { depth: depth + 1, icon: "select", label: &name, name: true, rename: true, actions: &actions, ..Default::default() },
        );
        if r.actions.contains(&select_target) || (r.double && !r.slow_rename) {
            apply_named_selection(app, &name);
        } else if r.actions.contains(&update_target) {
            let _ = app.run("named_selection.update", json!({ "selection": name }));
        } else if r.slow_rename {
            start_inline_rename(app, crate::context_menu::RenameWhat::Selection(name.clone()), r.name_at());
        }
        if r.clicked {
            app.tree.picked_named = Some(crate::context_menu::RenameWhat::Selection(name.clone()));
        }
        inline_rename(app, rows.ui(), r.name_at(), &name);
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::NamedSelection { name }));
        }
    }
}

/// Whether the Browser has the Exploded Views folder: the design has a view, or placements of a
/// deleted one are still shown. The Exploded View dialog's own preview doesn't count.
pub fn has_exploded_views_folder(app: &SolveApp) -> bool {
    !app.session.doc.assembly.exploded.is_empty() || (!app.session.exploded.is_empty() && !motion_preview_open(app))
}

/// The Exploded Views folder (#26898): an Assembled row and a row per exploded view of the
/// design, the one shown marked. A click on a row's mark, or a double-click on the row, shows that
/// view (Assembled shows the design's own placements). A shown view stays until another row is
/// picked. Drawn only while the design has an exploded view, or a deleted view's placements are
/// still shown (so Assembled can put the parts back), so designs without any look as they did.
fn exploded_view_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    if !has_exploded_views_folder(app) {
        return;
    }
    let key = "explodedviews";
    let open = is_open(app, key, true);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), icon: "folder", label: tr!("ui.exploded_views"), ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, true);
    }
    if let Some(p) = r.secondary {
        acts.menu = Some((p, Target::ExplodedViews));
    }
    if !open {
        return;
    }
    // A dialog's preview is no view of the design's, even with the same placements.
    let shown = solidcraft_engine::shown_exploded_view(&app.session).filter(|_| !motion_preview_open(app));
    // A view's placements stay shown after the view is deleted (#30315): Assembled is marked only
    // once the parts are back where the design places them.
    let apart = !app.session.exploded.is_empty();
    let hint = tr!("ui.exploded_views_show");
    let r = node_row(
        rows,
        Spec { key: "explodedview:assembled", ..Default::default() },
        Row {
            depth: depth + 1,
            icon: "component",
            label: tr!("ui.exploded_views_assembled"),
            radio: Some(!apart),
            radio_hint: hint,
            ..Default::default()
        },
    );
    publish_radio(&r, "explodedview:assembled");
    if (r.radio || r.double) && apart {
        show_exploded_view(app, None);
    }
    if let Some(p) = r.secondary {
        acts.menu = Some((p, Target::ExplodedViews));
    }
    let views: Vec<(u64, String)> = app.session.doc.assembly.exploded.iter().map(|v| (v.id, v.name.clone())).collect();
    for (id, name) in views {
        let row_key = format!("explodedview:{id}");
        let r = node_row(
            rows,
            Spec { key: &row_key, ..Default::default() },
            Row {
                depth: depth + 1,
                icon: "explode",
                label: &name,
                name: true,
                radio: Some(shown == Some(id)),
                radio_hint: hint,
                ..Default::default()
            },
        );
        publish_radio(&r, &row_key);
        if (r.radio || r.double) && shown != Some(id) {
            show_exploded_view(app, Some(id));
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::ExplodedView { id }));
        }
    }
}

/// The scenario handle of a row's radio, `activate:<key>`, as placements publish theirs.
fn publish_radio(r: &Hit, key: &str) {
    if let Some(at) = r.radio_at {
        crate::scenario::publish_handle(&format!("activate:{key}"), at);
    }
}

/// Whether a motion dialog (Exploded View or Motion Study) is open: it shows its own preview in
/// place of the occurrences' placements and puts back what was shown when it is cancelled, so
/// the Exploded Views folder shows no view meanwhile (#26898).
fn motion_preview_open(app: &SolveApp) -> bool {
    use crate::dialogs_motion::Mo;
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Motion(Mo::Explode { .. } | Mo::MotionStudy { .. })))
}

/// Show exploded view `id`, or the design's own placements (None), as Show Exploded View does.
pub fn show_exploded_view(app: &mut SolveApp, id: Option<u64>) {
    if motion_preview_open(app) {
        return;
    }
    if let Err(e) = app.run("explode.show", json!({ "view": id })) {
        app.set_status(e, true);
    }
}

/// The menu of the Exploded Views folder (and its Assembled row): a new view, and back to the
/// design's own placements while a view is shown.
pub fn exploded_views_items(app: &SolveApp) -> Vec<Item> {
    let apart = !app.session.exploded.is_empty();
    vec![
        crate::context_menu::cmd(app, "explode.create", "Exploded View"),
        Item::action("explode.show", "Collapse", "component").with(json!({ "view": null })).on_if(apart && !motion_preview_open(app)),
    ]
}

/// The menu of one exploded view in the Exploded Views folder.
pub fn exploded_view_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let shown = solidcraft_engine::shown_exploded_view(&app.session) == Some(id);
    vec![
        Item::action("explode.show", "Show", "explode").with(json!({ "view": id })).on_if(!shown && !motion_preview_open(app)),
        Item::sep(),
        Item::action("explode.delete", "Delete", "delete").with(json!({ "view": id })),
    ]
}

/// Select a named selection's items again (#18716).
pub fn apply_named_selection(app: &mut SolveApp, name: &str) {
    let_go_of_picks(app);
    let _ = app.run("named_selection.apply", json!({ "selection": name }));
}

/// Whether the menu of `target` offers Save Named Selection: the menu is the view's or a model
/// item's, and something of the model is selected (not sketch geometry or a drawing's items).
pub fn selection_savable(app: &SolveApp, target: &Target) -> bool {
    // Only on the menu of the view or of a model item, not on folders, tools or the app bar.
    matches!(
        target,
        Target::Viewport
            | Target::Body { .. }
            | Target::Sketch { .. }
            | Target::Feature { .. }
            | Target::Component { .. }
            | Target::Occurrence { .. }
            | Target::Group { .. }
    ) && app
        .session
        .selection
        .iter()
        .any(|s| matches!(s, Sel::Occurrence { .. } | Sel::Body { .. } | Sel::Face { .. } | Sel::Edge { .. } | Sel::Feature { .. }))
}

/// The menu of a named selection.
pub fn named_selection_items(app: &SolveApp, name: &str) -> Vec<Item> {
    let something = selection_savable(app, &Target::Viewport);
    vec![
        Item::action("named_selection.apply", solidcraft_ui_text::tr("ui.named_selection_select"), "select").with(json!({ "selection": name })),
        Item::action("named_selection.update", solidcraft_ui_text::tr("ui.named_selection_update"), "refresh")
            .with(json!({ "selection": name }))
            .on_if(something),
        Item::sep(),
        Item::action("ui.rename", "Rename", "rename").key("F2").with(json!({ "selection": name })),
        Item::action("named_selection.delete", "Delete", "delete").with(json!({ "selection": name })),
    ]
}

/// Turn the camera to a named view (a saved one or a standard one), animated.
pub fn restore_view(app: &mut SolveApp, name: &str) {
    if let Some((_, v)) = STANDARD_VIEWS.iter().find(|(l, _)| *l == name) {
        app.animate_view(v);
        return;
    }
    if app.run("view.apply", json!({ "view": name })).is_ok() {
        app.follow_view_request(true);
    }
}

/// Turn the camera to the saved view called `name`, by its own camera: `view.apply` reads a
/// name as a standard view first, so a view saved as `Top` would restore the standard one. The
/// camera is set as `view.apply` sets it (it refuses a camera that carries its own `up`).
pub fn restore_saved_view(app: &mut SolveApp, name: &str) {
    let frame = app.session.doc.view_frame;
    let saved = app.session.doc.named_views.iter().find(|v| v.name == name);
    let Some(camera) = saved.map(|v| solidcraft_engine::named_view_camera(v).in_frame(frame)) else { return };
    app.session.camera = Some(camera);
    app.follow_view_request(true);
}

/// Save the current camera as a named view.
pub fn save_view(app: &mut SolveApp, name: Option<&str>) -> Option<String> {
    // With its frame always said, so a camera still in another frame saves the view it shows.
    let cam = serde_json::to_value(app.cam.captured()).ok()?;
    let r = app.run("view.save", json!({ "name": name, "camera": cam })).ok()?;
    app.tree.collapsed.remove("namedviews");
    app.tree.expanded.insert("namedviews".into());
    r.get("view").and_then(Value::as_str).map(str::to_string)
}

/// The menu of a named view.
pub fn view_items(app: &SolveApp, name: &str) -> Vec<Item> {
    let saved = app.session.doc.named_views.iter().any(|v| v.name == name);
    vec![
        Item::action("ui.restoreView", "Restore", "home").with(json!({ "view": name })),
        Item::action("ui.updateView", "Update to Current View", "perspective").with(json!({ "view": name })).on_if(saved),
        Item::sep(),
        Item::action("ui.rename", "Rename", "rename").key("F2").with(json!({ "view": name })).on_if(saved),
        Item::action("view.delete", "Delete", "delete").with(json!({ "view": name })).on_if(saved),
    ]
}

/// The Analysis folder: a row per saved section of the design, each with an eye to show it beside
/// the others or hide it, a double-click to edit it, a slow second click to rename it and a menu
/// to delete it; then a row per plane of the section that is no saved section (a temporary one,
/// or made from a face's Section View), with its eye, double-click and menu (#822).
/// The Welds folder: every weld of the design ("W1 Fillet"), its eye showing or hiding its beads
/// (saved, an undo step), a double click opening it in the Weld panel, a right click its
/// menu. A weld whose bead cannot be built shows why. The user's groups hold welds as any
/// folder's groups hold items, or the folder lists them by type and size ([`weld_tree`], W41).
/// A search keeps the welds it found.
fn weld_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    keep_weld_alone(app);
    let hits = app.tree.search.hits();
    let ids: Vec<u64> = app.session.doc.welds.iter().map(|w| w.id).filter(|id| hits.is_none_or(|h| h.weld(*id))).collect();
    if ids.is_empty() {
        return;
    }
    let dim = app.session.welds_folder_hidden() || app.tree.search.on();
    let folder_hidden = app.session.welds_folder_hidden();
    let key = "welds";
    let start_open = rows_start_open(app);
    let open = is_open(app, key, start_open);
    let top = weld_top(app, "welds");
    // a drop on the folder row takes welds out of their groups, to the end
    let accept = |d: &Dragged, zone: Zone| zone == Zone::Into && same_document(app, d) && item_drag(d).is_some_and(|d| d.folder == "welds");
    let r = node_row(
        rows,
        Spec { key, drops: panel::Drops { before: false, into: true, after: false }, accept: Some(&accept), ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(!folder_hidden), icon: "folder", label: "Welds", dim, ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if r.eye {
        let _ = app.run("browser.visibility", json!({ "tree_folders": [solidcraft_engine::Session::WELDS_FOLDER], "visible": folder_hidden }));
    }
    if let Some(p) = r.secondary {
        acts.menu = Some((p, Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() }));
    }
    if let Some((d, _, source)) = r.dropped_as::<ItemDrag>() {
        let order = order_before(&top, &d.entries(), None);
        acts.drop_from(source, DropAction::Order { comp: 0, folder: "welds", keys: d.keys.clone(), groups: d.groups.clone(), order });
    }
    if !open {
        return;
    }
    let picked = selected_welds(app);
    let converted = app.session.converted_welds();
    weld_tree(app, rows, "welds", &ids, depth + 1, folder_hidden, acts, &mut |app, rows, acts, id, place| {
        let Some(w) = app.session.doc.welds.iter().find(|w| w.id == id) else { return };
        let mut label = format!("{} {}", w.name(), w.settings.kind_name(&crate::i18n::tr_dyn(&format!("ui.weld.type.{}", w.settings.kind_id()))));
        let emphasis = app.tree.search.hits().and_then(|h| h.span(&label));
        // (its review mark behind its name, T283)
        if w.review.is_some() {
            label = format!("{label} ({})", review_label(w.review));
        }
        // (and the last result of its tests, W71)
        if let Some(test) = w.tests.last() {
            label = format!("{label} ({} {})", test.method, test_label(test.result));
        }
        let suppressed = w.suppressed;
        let shown = !app.session.weld_hidden(id);
        // a suppressed weld builds nothing: no problem to tell
        // nor does one put aside with its suppressed part: grey too, its tip says which feature it is (some of its
        // spots put aside alone leave the row as it is, and its tip says so)
        let (aside, problem) = if suppressed { (None, None) } else { (app.session.weld_put_aside(id), app.session.weld_problem(id)) };
        // (one that found another part nearby while its own is suppressed is drawn there: marked, its tip says so)
        let elsewhere = app.session.weld_elsewhere(id).filter(|_| !suppressed && aside.is_none());
        let lost = problem.is_some() || elsewhere.is_some();
        let problem = problem.or_else(|| aside.clone()).or_else(|| app.session.weld_spots_aside(id).filter(|_| !suppressed)).or(elsewhere);
        let row_key = weld_row_key(id);
        let r = weld_item_row(
            app,
            rows,
            acts,
            id,
            place,
            &row_key,
            Row {
                depth: place.depth,
                // a weld that is bodies now shows and hides by their rows
                eye: (!converted.contains(&id)).then_some(shown),
                icon: "weld",
                label: &label,
                name: true,
                // suppressed reads faded, as a suppressed joint does
                dim: !shown || folder_hidden || place.faded || suppressed || aside.is_some(),
                selected: picked.contains(&id),
                emphasis,
                tip: problem.as_deref(),
                rename: true,
                status: lost.then_some(Status::Warning),
                ..Default::default()
            },
        );
        if r.hovered {
            hover_weld(app, id);
        }
        if r.eye {
            set_welds_shown(app, "welds", &[id], !shown);
        }
        if r.clicked {
            pick_weld_row(app, id, r.how.as_ref(), weld_row_key);
        }
        if r.double {
            crate::dialogs_weld::edit(app, id);
        } else if r.slow_rename && app.dialog.is_none() {
            start_inline_rename(app, crate::context_menu::RenameWhat::Weld(id), r.name_at());
        }
        inline_rename(app, rows.ui(), r.name_at(), &label);
        if let Some(p) = r.secondary {
            right_click_weld(app, id, false);
            acts.menu = Some((p, Target::Weld { id }));
        }
    });
}

/// Where a weld's row is drawn in a weld folder's tree (W41): the folder (`welds` or
/// `weld_symbols`), the user's group holding it (none at the top level), the folder's top level
/// as drawn (for a drop before a top-level row), its depth, whether a hidden group above fades
/// it, and whether the folder is listed by type and size, whose groups are not the user's: its
/// rows then neither drag nor take drops.
pub(crate) struct WeldPlace<'a> {
    pub(crate) folder: &'static str,
    pub(crate) group: Option<ObjectId>,
    pub(crate) top: &'a [BrowserEntry],
    pub(crate) depth: usize,
    pub(crate) faded: bool,
    pub(crate) by_kind: bool,
}

/// What draws one weld's row in [`weld_tree`]: the app, the rows, the browser's actions, the
/// weld's id and its place.
pub(crate) type WeldRowFn<'f> = dyn FnMut(&mut SolveApp, &mut Rows<'_>, &mut Actions, u64, &WeldPlace<'_>) + 'f;

/// The top level of a weld folder as drawn: the entries its order list names (welds that are
/// gone left out), then the welds in no group and not named there, in the design's order.
pub(crate) fn weld_top(app: &SolveApp, folder: &str) -> Vec<BrowserEntry> {
    let doc = &app.session.doc;
    let live = |k: &str| k.parse::<u64>().is_ok_and(|id| doc.welds.iter().any(|w| w.id == id));
    let mut top: Vec<BrowserEntry> = doc.ordered_entries(0, folder, None).into_iter().filter(|e| e.as_item().is_none_or(live)).collect();
    for w in &doc.welds {
        let key = w.id.to_string();
        if doc.group_of_item(0, folder, &key).is_none() && !top.iter().any(|e| e.is_item(&key)) {
            top.push(BrowserEntry::Item(key));
        }
    }
    top
}

/// What a weld folder's own groups are made by (W64).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WeldGroupsBy {
    #[default]
    Kind,
    Process,
    Review,
}

/// What weld folder `folder` is grouped by; `None` while it lists the user's groups.
pub(crate) fn welds_grouped_by(app: &SolveApp, folder: &str) -> Option<WeldGroupsBy> {
    app.tree.weld_kind_folders.contains(folder).then(|| app.tree.weld_groups_by.get(folder).copied().unwrap_or_default())
}

/// Takes the grouping of weld folder `folder` off, and notes `by` ("process", "review", else type and size) as its next
/// one. Whether it was grouped by that already: then the user's groups are listed again.
pub(crate) fn regroup_welds(app: &mut SolveApp, folder: &str, by: Option<&str>) -> bool {
    let by = match by {
        Some("process") => WeldGroupsBy::Process,
        Some("review") => WeldGroupsBy::Review,
        _ => WeldGroupsBy::Kind,
    };
    let same = welds_grouped_by(app, folder) == Some(by);
    app.tree.weld_kind_folders.remove(folder);
    app.tree.weld_groups_by.insert(folder.to_owned(), by);
    same
}

/// The group weld `w` is listed in, in weld folder `folder` grouped by type and size, by process or by review mark.
pub(crate) fn weld_group_label(app: &SolveApp, folder: &str, w: &solidcraft_engine::doc::weld::WeldRecord) -> String {
    match welds_grouped_by(app, folder).unwrap_or_default() {
        WeldGroupsBy::Kind => weld_kind_label(w),
        WeldGroupsBy::Process => {
            let Some(process) = w.settings.process.as_deref().filter(|p| !p.is_empty()) else { return tr!("ui.weld.process_group.none").to_owned() };
            let known = crate::weld_panel::processes_of(&w.settings.weld_type).into_iter().find(|(number, _)| *number == process);
            known.map_or(process, |(_, name)| name).to_owned()
        }
        WeldGroupsBy::Review if w.review.is_none() => tr!("ui.weld.review_group.none").to_owned(),
        WeldGroupsBy::Review => review_label(w.review).to_owned(),
    }
}

/// The group a weld is listed in by type and size (W41): "Fillet a4", the size its type is
/// given by first; the type alone for a weld with no size; "Weld nut M8" for
/// one that holds a weld-on part. A weld with its own other side names
/// both, "Fillet a5 + Fillet a3" (ISO 2553:2019 5.4.2, 5.5.1: each side dimensioned on its own).
pub(crate) fn weld_kind_label(w: &solidcraft_engine::doc::weld::WeldRecord) -> String {
    let label = |s: &solidcraft_engine::doc::weld::WeldSettings| {
        let kind = crate::i18n::tr_dyn(&format!("ui.weld.type.{}", s.kind_id()));
        if s.on_part.is_some() {
            return s.kind_name(&kind);
        }
        let size = solidcraft_engine::doc::weld::size_keys(&s.weld_type).iter().find_map(|k| s.size.get(*k).map(|v| (*k, *v)));
        match size {
            // `{}` writes 4 for 4.0; to the thousandth, as sizes are typed
            Some((k, v)) => format!("{kind} {k}{}", (v * 1000.0).round() / 1000.0),
            None => kind,
        }
    };
    let Some((arrow, other)) = w.settings.sides_apart() else { return label(&w.settings) };
    let (arrow, other) = (label(&arrow), label(&other));
    if arrow == other { arrow } else { format!("{arrow} + {other}") }
}

/// Welds `ids` by status, for the Welds folder listed so (W64), each as its row reads: the ones that do not build
/// first, then the built (one hidden with its sheet unfolded flat among them), the suppressed with those put aside
/// with their suppressed part, and those of `converted`, which are bodies now.
pub(crate) fn welds_by_status(app: &SolveApp, ids: &[u64], converted: &BTreeSet<u64>) -> Vec<(String, Vec<u64>)> {
    let aside = app.session.welds_put_aside();
    let status = |w: &solidcraft_engine::doc::weld::WeldRecord| {
        if converted.contains(&w.id) {
            3
        } else if w.suppressed || aside.contains(&w.id) {
            2
        } else {
            usize::from(app.session.weld_problem(w.id).is_none())
        }
    };
    let listed: Vec<(usize, u64)> = app.session.doc.welds.iter().filter(|w| ids.contains(&w.id)).map(|w| (status(w), w.id)).collect();
    let names = [
        tr!("ui.weld.status_group.failed"),
        tr!("ui.weld.status_group.built"),
        tr!("ui.weld.status_group.suppressed"),
        tr!("ui.weld.status_group.bodies"),
    ];
    let groups = names.iter().enumerate().map(|(at, name)| {
        let members: Vec<u64> = listed.iter().filter(|(status, _)| *status == at).map(|(_, id)| *id).collect();
        ((*name).to_owned(), members)
    });
    groups.filter(|(_, members)| !members.is_empty()).collect()
}

/// The rows of a weld folder below its folder row (W41): `ids`, the welds it lists, in the
/// user's groups (the shared browser groups of folder `folder`, which drag, drop, rename and
/// nest as in every folder), or grouped by type and size while the folder's menu says so. `item`
/// draws a weld's own row.
#[allow(clippy::too_many_arguments)]
pub(crate) fn weld_tree(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    folder: &'static str,
    ids: &[u64],
    depth: usize,
    faded: bool,
    acts: &mut Actions,
    item: &mut WeldRowFn<'_>,
) {
    // A search dims what only holds its matches.
    let dim = faded || app.tree.search.on();
    let by_status = folder == "welds" && app.tree.welds_by_status;
    if by_status || app.tree.weld_kind_folders.contains(folder) {
        // (beads that are bodies now show and hide by their own rows)
        let converted = if folder == "welds" { app.session.converted_welds() } else { BTreeSet::new() };
        let mut kinds = if by_status { welds_by_status(app, ids, &converted) } else { Vec::new() };
        for w in app.session.doc.welds.iter().filter(|w| !by_status && ids.contains(&w.id)) {
            let label = weld_group_label(app, folder, w);
            match kinds.iter_mut().find(|(l, _)| *l == label) {
                Some((_, members)) => members.push(w.id),
                None => kinds.push((label, vec![w.id])),
            }
        }
        if welds_grouped_by(app, folder) == Some(WeldGroupsBy::Review) {
            // (not marked first, then as far as the review goes)
            use solidcraft_engine::doc::weld::WeldReview;
            let mark = |id: &u64| app.session.doc.welds.iter().find(|w| w.id == *id).and_then(|w| w.review);
            kinds.sort_by_key(|(_, members)| {
                let mark = members.first().and_then(mark);
                WeldReview::ALL.iter().position(|one| Some(*one) == mark).map_or(0, |k| k + 1)
            });
        }
        for (label, members) in kinds {
            let key = format!("{folder}/kind/{label}");
            let open = is_open(app, &key, true);
            let count = members.len().to_string();
            // the group's eye is its welds' own, as a user's group's is (W64)
            let eyes: Vec<u64> = members.iter().copied().filter(|id| !converted.contains(id)).collect();
            let shown = eyes.is_empty() || eyes.iter().any(|id| weld_shown(app, folder, *id));
            let r = node_row(
                rows,
                Spec { key: &key, ..Default::default() },
                Row {
                    depth,
                    fold: Some(open),
                    eye: (!eyes.is_empty()).then_some(shown),
                    icon: "folder",
                    label: &label,
                    count: &count,
                    dim: dim || !shown,
                    ..Default::default()
                },
            );
            let faded = faded || !shown;
            if r.eye {
                set_welds_shown(app, folder, &eyes, !shown);
            }
            if r.fold || r.clicked {
                toggle(app, &key, true);
            }
            if open {
                for id in members {
                    item(app, rows, acts, id, &WeldPlace { folder, group: None, top: &[], depth: depth + 1, faded, by_kind: true });
                }
            }
        }
        return;
    }
    let top = weld_top(app, folder);
    weld_level(app, rows, folder, &top, None, &top, ids, depth, faded, acts, item, solidcraft_engine::doc::MAX_GROUP_NESTING);
}

/// One level of a weld folder's user groups: `entries` (a group's, or the top level's), groups
/// as group rows with their own rows below them while open, welds by `item`.
#[allow(clippy::too_many_arguments)]
fn weld_level(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    folder: &'static str,
    entries: &[BrowserEntry],
    holder: Option<ObjectId>,
    top: &[BrowserEntry],
    ids: &[u64],
    depth: usize,
    faded: bool,
    acts: &mut Actions,
    item: &mut WeldRowFn<'_>,
    left: usize,
) {
    for e in entries {
        let id = match e {
            BrowserEntry::Item(k) => {
                if let Some(w) = k.parse::<u64>().ok().filter(|w| ids.contains(w)) {
                    item(app, rows, acts, w, &WeldPlace { folder, group: holder, top, depth, faded, by_kind: false });
                }
                continue;
            }
            BrowserEntry::Group(id) => *id,
        };
        let Some(name) = app.session.doc.browser_group(id).map(|g| g.name.clone()) else { continue };
        let gkey = format!("c0/g{id}");
        // the welds in the group and in the groups inside it
        let doc = &app.session.doc;
        let held = doc.browser_groups.iter().filter(|g| doc.group_within(g.id, id)).flat_map(|g| g.item_keys());
        let inside: Vec<u64> = held.filter_map(|k| k.parse().ok()).filter(|w| ids.contains(w)).collect();
        let searching = app.tree.search.on();
        if searching && inside.is_empty() {
            continue;
        }
        let gshown = inside.is_empty() || inside.iter().any(|w| weld_shown(app, folder, *w));
        let gopen = is_open(app, &gkey, true);
        let count = inside.len().to_string();
        let level_of = app.session.doc.group_level(id);
        let fits = |d: &ItemDrag, parent_level: usize| {
            let doc = &app.session.doc;
            d.groups.iter().all(|g| !doc.group_within(id, *g) && parent_level + doc.group_height(*g) <= solidcraft_engine::doc::MAX_GROUP_NESTING)
        };
        // the top of the row puts the drop before the group; the rest puts it inside
        let accept = |d: &Dragged, zone: Zone| {
            same_document(app, d)
                && item_drag(d).is_some_and(|d| d.folder == folder && fits(d, if zone == Zone::Before { level_of - 1 } else { level_of }))
        };
        let r = node_row(
            rows,
            Spec {
                key: &gkey,
                drag: Some(DRAG_ITEMS),
                drops: panel::Drops { before: true, into: true, after: false },
                accept: Some(&accept),
                ..Default::default()
            },
            Row {
                depth,
                fold: Some(gopen),
                eye: Some(gshown),
                icon: "folder",
                label: &name,
                name: true,
                rename: true,
                dim: faded || !gshown || searching,
                count: &count,
                ..Default::default()
            },
        );
        if r.drag_started {
            rows.drag_with(vec![node_id(&gkey)], Some(Payload::new(ItemDrag { comp: 0, folder, keys: Vec::new(), groups: vec![id] })));
        }
        if r.slow_rename {
            start_inline_rename(app, crate::context_menu::RenameWhat::Group(id), r.name_at());
        } else if r.fold || r.clicked {
            toggle(app, &gkey, true);
        }
        inline_rename(app, rows.ui(), r.name_at(), &name);
        if r.eye {
            // the group's eye is its welds' own: all shown when any was hidden, else all hidden
            set_welds_shown(app, folder, &inside, !gshown);
        }
        if r.hovered && folder == "welds" {
            acts.hover(app.session.weld_bead_names(&inside).iter());
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::Group { id, scope: "c0".into() }));
        }
        if let Some((d, zone, source)) = r.dropped_as::<ItemDrag>() {
            let (keys, groups) = (d.keys.clone(), d.groups.clone());
            let action = match (zone, holder) {
                (Zone::Into, _) => DropAction::Move { comp: 0, folder, keys, groups, group: Some(id), before: None },
                (Zone::Before | Zone::After, Some(h)) => {
                    DropAction::Move { comp: 0, folder, keys, groups, group: Some(h), before: Some(BrowserEntry::Group(id)) }
                }
                (Zone::Before | Zone::After, None) => {
                    DropAction::Order { comp: 0, folder, order: order_before(top, &d.entries(), Some(&BrowserEntry::Group(id))), keys, groups }
                }
            };
            acts.drop_from(source, action);
        }
        if gopen && left > 0 {
            let inner = app.session.doc.ordered_entries(0, folder, Some(id));
            weld_level(app, rows, folder, &inner, Some(id), top, ids, depth + 1, faded || !gshown, acts, item, left - 1);
        }
    }
}

/// Whether weld `id` shows in a weld folder: its beads (`welds`) or its symbol (`weld_symbols`).
fn weld_shown(app: &SolveApp, folder: &str, id: u64) -> bool {
    if folder == "welds" { !app.session.weld_hidden(id) } else { !app.session.visibility.hidden_weld_symbols.contains(&id) }
}

/// The command, with its parameters, that shows or hides the beads (`welds`) or the symbols
/// (`weld_symbols`) of welds `ids`: one undo step.
fn weld_eye_command(folder: &str, ids: &[u64], show: bool) -> (&'static str, Value) {
    if folder == "welds" {
        let keys: Vec<String> = ids.iter().map(|id| solidcraft_engine::Session::weld_bead_key(*id)).collect();
        ("browser.visibility", json!({ "tree_folders": keys, "visible": show }))
    } else {
        ("weld.symbol.visibility", json!({ "ids": ids, "visible": show }))
    }
}

/// Show or hide welds `ids` in a weld folder, as their own eyes do.
pub(crate) fn set_welds_shown(app: &mut SolveApp, folder: &str, ids: &[u64], show: bool) {
    if !ids.is_empty() {
        let (command, params) = weld_eye_command(folder, ids, show);
        let _ = app.run(command, params);
    }
}

/// Show/Hide for the beads (`welds`) or the symbols (`weld_symbols`) of welds `ids`, in their menu
/// and for V: all hidden when any shows, else all shown, as for everything else. Greyed out where
/// there is nothing of the weld to hide: its beads are bodies now, its symbol was deleted.
pub(crate) fn weld_eye_item(app: &SolveApp, folder: &str, ids: &[u64]) -> Item {
    let converted = app.session.converted_welds();
    let welds = app.session.doc.welds.iter().filter(|w| ids.contains(&w.id));
    let ids: Vec<u64> = welds.filter(|w| if folder == "welds" { !converted.contains(&w.id) } else { !w.symbol_deleted }).map(|w| w.id).collect();
    let show = !ids.iter().any(|id| weld_shown(app, folder, *id));
    let (command, params) = weld_eye_command(folder, &ids, show);
    Item::action(command, "Show/Hide", "eye").key("V").with(params).on_if(!ids.is_empty())
}

/// Isolate in a weld's menu (W64): of welds `ids`, those with a bead to show stay (not a suppressed one, one put
/// aside with its suppressed part, nor one that is bodies now). Greyed out where no other weld is there to hide.
fn isolate_welds_item(app: &SolveApp, ids: &[u64]) -> Item {
    let (converted, aside) = (app.session.converted_welds(), app.session.welds_put_aside());
    let all: Vec<_> = app.session.doc.welds.iter().filter(|w| !converted.contains(&w.id)).collect();
    let welds: Vec<u64> = all.iter().filter(|w| ids.contains(&w.id) && !w.suppressed && !aside.contains(&w.id)).map(|w| w.id).collect();
    let key = crate::context_menu::isolate_key(app);
    Item::action("ui.isolate", "Isolate", "body").key(&key).with(json!({ "welds": welds })).on_if(!welds.is_empty() && welds.len() < all.len())
}

/// Whether welds are picked that Isolate keeps: its button on the navigation bar is live.
pub(crate) fn can_isolate_picked_welds(app: &SolveApp) -> bool {
    let picked = selected_welds(app);
    !picked.is_empty() && isolate_welds_item(app, &picked).enabled
}

/// The beads of welds `ids` alone stay in the view, with every part, until Exit Isolation.
pub(crate) fn isolate_welds(app: &mut SolveApp, ids: &[u64]) {
    let keys: Vec<String> = ids.iter().map(|id| solidcraft_engine::Session::weld_bead_key(*id)).collect();
    if let Err(why) = app.run("browser.visibility", json!({ "tree_folders": keys, "visible": true, "isolate": true })) {
        app.set_status(why, true);
    }
}

/// Isolate's key and button with welds picked, which the engine's selection does not hold: as Isolate in their
/// menu. False where that has nothing to isolate.
pub(crate) fn isolate_picked_welds(app: &mut SolveApp) -> bool {
    let picked = selected_welds(app);
    let item = isolate_welds_item(app, &picked);
    crate::context_menu::run_item(app, &item, Pos2::ZERO);
    item.enabled
}

/// Whether welds `ids` are exactly the ones whose beads show; one that is bodies now has none.
pub(crate) fn welds_alone(app: &SolveApp, ids: &[u64]) -> bool {
    let converted = app.session.converted_welds();
    let mut beads = app.session.doc.welds.iter().filter(|w| !converted.contains(&w.id));
    !app.session.welds_folder_hidden() && beads.all(|w| app.session.weld_hidden(w.id) != ids.contains(&w.id))
}

/// [`weld_eye_item`] for the part of the welds the menu was not opened on, so by name: Hide Symbol
/// in a bead's menu, Hide Bead in a symbol's. V stays the clicked part's.
fn other_weld_eye_item(app: &SolveApp, folder: &str, ids: &[u64]) -> Item {
    let item = weld_eye_item(app, folder, ids);
    let show = item.params.as_ref().is_some_and(|p| p["visible"] == true);
    let label = match (folder, show) {
        ("welds", true) => tr!("ui.weld.show_bead"),
        ("welds", false) => tr!("ui.weld.hide_bead"),
        (_, true) => tr!("ui.weld.show_symbol"),
        (_, false) => tr!("ui.weld.hide_symbol"),
    };
    Item { label: label.into(), shortcut: String::new(), ..item }
}

/// Weld `id`'s row in a weld folder (W41): an item of the selection that drags with the other
/// picked welds before another row or into a group, as an item of any folder does. The caller
/// acts on its clicks, eye and menu.
#[allow(clippy::too_many_arguments)]
pub(crate) fn weld_item_row(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    acts: &mut Actions,
    id: u64,
    place: &WeldPlace<'_>,
    row_key: &str,
    row: Row<'_>,
) -> Hit {
    let (key, folder, group) = (id.to_string(), place.folder, place.group);
    let fits = |d: &ItemDrag| {
        let doc = &app.session.doc;
        let level = group.map_or(0, |g| doc.group_level(g));
        d.groups
            .iter()
            .all(|g| group.is_none_or(|h| !doc.group_within(h, *g)) && level + doc.group_height(*g) <= solidcraft_engine::doc::MAX_GROUP_NESTING)
    };
    let accept = |d: &Dragged, zone: Zone| {
        zone == Zone::Before && same_document(app, d) && item_drag(d).is_some_and(|d| d.folder == folder && !d.keys.contains(&key) && fits(d))
    };
    let movable = !place.by_kind;
    let r = node_row(
        rows,
        Spec {
            key: row_key,
            item: true,
            class: class::WELD,
            drag: movable.then_some(DRAG_ITEMS),
            drops: panel::Drops { before: movable, into: false, after: false },
            accept: Some(&accept),
        },
        row,
    );
    if r.drag_started {
        let picked = selected_welds(app);
        let dragged = if picked.contains(&id) { picked } else { vec![id] };
        let keys = dragged.iter().map(u64::to_string).collect();
        rows.drag_with(vec![node_id(row_key)], Some(Payload::new(ItemDrag { comp: 0, folder, keys, groups: Vec::new() })));
    }
    if let Some((d, _, source)) = r.dropped_as::<ItemDrag>() {
        let before = BrowserEntry::Item(key.clone());
        let (keys, groups) = (d.keys.clone(), d.groups.clone());
        let action = match group {
            Some(g) => DropAction::Move { comp: 0, folder, keys, groups, group: Some(g), before: Some(before) },
            None => DropAction::Order { comp: 0, folder, order: order_before(place.top, &d.entries(), Some(&before)), keys, groups },
        };
        acts.drop_from(source, action);
    }
    r
}

/// Select weld `id` alone, as a click on its row in the Welds folder or on its bead in the view
/// does: whatever else was selected or picked in the Browser lets go, as for a joint's row
/// ([`crate::dialogs_assembly::pick_joint`]), so the weld is what Delete takes.
pub(crate) fn select_weld(app: &mut SolveApp, id: u64) {
    app.tree.picked_timeline_groups.clear();
    app.tree.timeline_anchor = None;
    app.tree.picked_joints.clear();
    app.tree.picked_links.clear();
    app.tree.picked_canvases.clear();
    app.tree.picked_components.clear();
    let _ = app.run("select.clear", json!({}));
    app.tree.selected_weld = Some(id);
    app.tree.selected_weld_in = app.session.uid;
    app.tree.picked_welds = vec![id];
    app.tree.weld_symbol_picked = false;
}

/// A right-click on weld `id`'s bead, or on its `symbol`, in the view or on its row: outside the
/// picked welds it picks its weld alone, as on a joint.
pub(crate) fn right_click_weld(app: &mut SolveApp, id: u64, symbol: bool) {
    if !selected_welds(app).contains(&id) {
        select_weld(app, id);
    }
    app.tree.weld_symbol_picked = symbol;
}

/// Next Weld and Previous Weld (`command`, W66): the weld after or before the selected one is
/// selected, as by a click on its row, and its beads framed, or the faces picked for a failed one
/// without a bead. One with neither on show (hidden, suppressed) is selected with the view left
/// where it is.
pub(crate) fn step_weld(app: &mut SolveApp, command: &str) {
    // selecting a weld clears the selection, which an open tool or dialog has its picks in
    if app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        app.set_localized_status(tr!("ui.edit_in_place_busy").to_string(), true);
        return;
    }
    let from = selected_weld(app);
    let found = match app.run(command, json!({ "id": from })) {
        Ok(found) => found,
        Err(why) => return app.set_status(why, true),
    };
    let number = |key: &str| found.get(key).and_then(Value::as_u64).unwrap_or_default();
    let id = number("id");
    let Some(name) = app.session.doc.welds.iter().find(|w| w.id == id).map(|w| w.name()) else { return };
    select_weld(app, id);
    if let Some(bounds) = crate::viewport::weld_bounds(app, id) {
        app.frame_bounds(bounds);
    }
    app.set_localized_status(tr!("ui.weld.step", weld = &name, place = &number("place").to_string(), count = &number("count").to_string()), false);
}

/// Convert Welds to Bodies and Weld Symbol Look (`command`) picked in the command search or by a
/// key: on the selected welds, as from their menu; the look is set in the Weld panel. With none
/// selected it says so: run with no values the first converts every weld and the second clears the
/// design's look.
pub(crate) fn start_on_welds(app: &mut SolveApp, command: &str) {
    if app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        app.set_localized_status(tr!("ui.edit_in_place_busy").to_string(), true);
        return;
    }
    let ids = selected_welds(app);
    let Some(id) = selected_weld(app) else {
        app.set_localized_status(tr!("ui.weld.select_first").to_string(), true);
        return;
    };
    if command == "weld.symbol.look" {
        crate::dialogs_weld::edit(app, id);
        return;
    }
    let item = weld_to_bodies_item(app, "", &ids);
    if item.enabled {
        crate::context_menu::run_item(app, &item, egui::Pos2::ZERO);
    } else {
        app.set_localized_status(tr!("ui.weld.none_to_convert").to_string(), true);
    }
}

/// The Welds folder's row key of weld `id`.
pub(crate) fn weld_row_key(id: u64) -> String {
    format!("weld:{id}")
}

/// Pick weld `id` as a Ctrl click (`add`) or a plain click does, in the Welds folder or on its bead
/// in the view: Ctrl adds it to the picked welds or takes it out (W87).
pub(crate) fn pick_weld(app: &mut SolveApp, id: u64, add: bool) {
    let mut picked = if add { selected_welds(app) } else { Vec::new() };
    if add && picked.contains(&id) {
        picked.retain(|w| *w != id);
    } else {
        picked.push(id);
    }
    set_picked_welds(app, picked, id);
}

/// A click on weld `id`'s row as the Browser tells it (`how`): it alone, Ctrl adds or takes it
/// out, Shift the welds from the anchor's row to it (rows keyed by `key`), as for every item row.
pub(crate) fn pick_weld_row(app: &mut SolveApp, id: u64, how: Option<&How>, key: fn(u64) -> String) {
    let span = |app: &SolveApp, rows: &[NodeId]| -> Vec<u64> {
        app.session.doc.welds.iter().map(|w| w.id).filter(|w| rows.contains(&node_id(&key(*w)))).collect()
    };
    match how {
        Some(How::Toggle) => pick_weld(app, id, true),
        Some(How::Range(rows)) => {
            let picked = span(app, rows);
            set_picked_welds(app, picked, id);
        }
        Some(How::RangeAdd(rows)) => {
            let mut picked = selected_welds(app);
            for w in span(app, rows) {
                if !picked.contains(&w) {
                    picked.push(w);
                }
            }
            set_picked_welds(app, picked, id);
        }
        Some(How::Only) | None => select_weld(app, id),
    }
}

/// No weld is selected any more: the beads and rows that were lit are not.
pub(crate) fn let_go_of_welds(app: &mut SolveApp) {
    app.tree.selected_weld = None;
    app.tree.picked_welds.clear();
}

/// Pick `picked` (the welds the clicks chose), `last` the selected one when among them.
pub(crate) fn set_picked_welds(app: &mut SolveApp, picked: Vec<u64>, last: u64) {
    let Some(&end) = picked.last() else {
        app.tree.selected_weld = None;
        app.tree.picked_welds.clear();
        return;
    };
    select_weld(app, if picked.contains(&last) { last } else { end });
    app.tree.picked_welds = picked;
}

/// What is picked in the Browser beside the view's selection, kept while the menu of a right-click
/// that replaced it is open ([`browser_picks`], [`put_back_picks`]).
pub(crate) struct PicksUnderMenu {
    components: Vec<u64>,
    canvases: Vec<ObjectId>,
    joints: Vec<u64>,
    links: Vec<usize>,
    timeline_groups: Vec<ObjectId>,
    timeline_anchor: Option<String>,
    weld: Option<u64>,
    welds: Vec<u64>,
    weld_symbol: bool,
}

pub(crate) fn browser_picks(app: &SolveApp) -> PicksUnderMenu {
    PicksUnderMenu {
        components: app.tree.picked_components.clone(),
        canvases: app.tree.picked_canvases.clone(),
        joints: app.tree.picked_joints.clone(),
        links: app.tree.picked_links.clone(),
        timeline_groups: app.tree.picked_timeline_groups.clone(),
        timeline_anchor: app.tree.timeline_anchor.clone(),
        weld: selected_weld(app),
        welds: selected_welds(app),
        weld_symbol: app.tree.weld_symbol_picked,
    }
}

pub(crate) fn put_back_picks(app: &mut SolveApp, picks: PicksUnderMenu) {
    app.tree.picked_components = picks.components;
    app.tree.picked_canvases = picks.canvases;
    app.tree.picked_joints = picks.joints;
    app.tree.picked_links = picks.links;
    app.tree.picked_timeline_groups = picks.timeline_groups;
    app.tree.timeline_anchor = picks.timeline_anchor;
    app.tree.selected_weld = picks.weld;
    app.tree.selected_weld_in = app.session.uid;
    app.tree.picked_welds = picks.welds;
    app.tree.weld_symbol_picked = picks.weld_symbol;
}

/// Every picked weld while the selected one is the selected thing ([`selected_weld`]), in the
/// order picked; none otherwise.
pub(crate) fn selected_welds(app: &SolveApp) -> Vec<u64> {
    let Some(first) = selected_weld(app) else { return Vec::new() };
    let mut all: Vec<u64> = app.tree.picked_welds.iter().copied().filter(|id| app.session.doc.welds.iter().any(|w| w.id == *id)).collect();
    if !all.contains(&first) {
        all.push(first);
    }
    all
}

/// The welds a menu opened on weld `id`'s row acts on: every picked weld when it is one of them,
/// else it alone.
pub(crate) fn welds_acted_on(app: &SolveApp, id: u64) -> Vec<u64> {
    let picked = selected_welds(app);
    if picked.contains(&id) { picked } else { vec![id] }
}

/// Note the weld whose symbol's row is under the pointer: the Browser lights its beads after the
/// Annotations folder's rows, as a weld row's ([`light_hovered_weld`]).
pub(crate) fn hover_weld(app: &mut SolveApp, id: u64) {
    app.tree.hovered_weld = Some(id);
}

/// Light the beads of the weld whose row is under the pointer, as a body row lights its body: the
/// view draws a lit bead ghostly yellow ([`lit_welds`]).
fn light_hovered_weld(app: &mut SolveApp, acts: &mut Actions) {
    if let Some(id) = app.tree.hovered_weld.take() {
        acts.hover(app.session.weld_bead_names(&[id]).iter());
    }
}

/// The weld whose bead is under the pointer in the view.
pub(crate) fn weld_under_pointer(app: &SolveApp) -> Option<u64> {
    use crate::viewport::Hit;
    match &app.viewport.hover {
        Some(Hit::Face { body, .. } | Hit::Edge { body, .. } | Hit::Vertex { body, .. }) => app.session.weld_of_body(body),
        _ => None,
    }
}

/// The welds whose beads are lit ghostly yellow besides those a row under the pointer lights
/// (W87): the picked ones and the one whose bead is under the pointer.
pub(crate) fn lit_welds(app: &SolveApp) -> Vec<u64> {
    let mut lit = selected_welds(app);
    lit.extend(weld_under_pointer(app));
    lit
}

/// The selected weld while it is the selected thing: a weld of the design shown, with nothing
/// else selected in the view or picked in the Browser. Its row is lit and Delete removes it only
/// then.
pub(crate) fn selected_weld(app: &SolveApp) -> Option<u64> {
    let id = app.tree.selected_weld?;
    let alone = app.tree.selected_weld_in == app.session.uid
        && !app.session.has_selection()
        && app.tree.picked_components.is_empty()
        && app.tree.picked_canvases.is_empty()
        && app.tree.picked_joints.is_empty()
        && app.tree.picked_links.is_empty()
        && app.tree.picked_timeline_groups.is_empty();
    (alone && app.session.doc.welds.iter().any(|w| w.id == id)).then_some(id)
}

/// Let the selected weld go once it is no longer the selected thing ([`selected_weld`]): another
/// item was selected by any way there is, the weld is gone, or another design is shown. It never
/// comes back as selected when that other selection is cleared.
pub(crate) fn keep_weld_alone(app: &mut SolveApp) {
    if app.tree.selected_weld.is_some() && selected_weld(app).is_none() {
        app.tree.selected_weld = None;
    }
}

/// The weld Delete removes now: the selected one ([`selected_weld`]), with no dialog or tool
/// open (they keep Delete for their own picks) and not behind an open drawing.
pub(crate) fn weld_to_delete(app: &SolveApp) -> Option<u64> {
    selected_weld(app).filter(|_| app.dialog.is_none() && app.tool.is_none() && !crate::drawing_workspace::active(app))
}

/// Delete's part for a selected weld (the Delete and Backspace keys, and a menu's Delete): the
/// whole weld goes, by `weld.delete`, whether its bead was clicked in the view or its row in the
/// Welds folder. Whether there was a weld to delete ([`weld_to_delete`]): it was deleted, or the
/// status line says why not.
pub(crate) fn delete_selected_weld(app: &mut SolveApp) -> bool {
    if weld_to_delete(app).is_none() {
        return false;
    }
    // every picked weld, in one undo step (W87)
    let ids = selected_welds(app);
    app.tree.selected_weld = None;
    app.tree.picked_welds.clear();
    if let Err(why) = app.run("weld.delete", json!({ "ids": ids })) {
        app.set_status(why, true);
    }
    true
}

/// A weld's menu in the Welds folder: Weld Like This for the weld clicked, the rest for
/// every picked weld
/// when it is one of them ([`welds_acted_on`]).
pub fn weld_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let ids = welds_acted_on(app, id);
    let welds: Vec<&solidcraft_engine::doc::weld::WeldRecord> = app.session.doc.welds.iter().filter(|w| ids.contains(&w.id)).collect();
    let suppressed = !welds.is_empty() && welds.iter().all(|w| w.suppressed);
    let deleted: Vec<u64> = welds.iter().filter(|w| w.symbol_deleted).map(|w| w.id).collect();
    let step = |command: &str, label: &str| {
        let key = crate::keymap::display_for(app, command).unwrap_or_default();
        Item::action(command, label, "weld").key(&key).with(json!({ "weld": id })).on_if(app.session.doc.welds.len() > 1)
    };
    let mut items = vec![
        Item::action("ui.weldEdit", "Edit Weld", "weld").with(json!({ "weld": id })),
        Item::action("ui.weldLike", tr!("cmd.weld.like"), "weld").with(json!({ "weld": id })),
        Item::sep(),
        step("weld.next", tr!("cmd.weld.next")),
        step("weld.previous", tr!("cmd.weld.previous")),
        Item::sep(),
        Item::action("weld.suppress", if suppressed { "Unsuppress" } else { "Suppress" }, "suppress")
            .with(json!({ "ids": ids, "suppressed": !suppressed })),
        weld_eye_item(app, "welds", &ids),
        other_weld_eye_item(app, "weld_symbols", &ids),
        isolate_welds_item(app, &ids),
        review_item(&welds),
        tests_item(&welds),
    ];
    // (several picked: their data in one form, W65)
    if ids.len() > 1
        && let Some(edit) = items.first_mut()
    {
        *edit = Item::action("ui.weldEdit", tr!("cmd.weld.edit"), "weld").with(json!({ "welds": ids }));
    }
    // a symbol deleted from the model comes back from its weld's menu
    if !deleted.is_empty() {
        items.push(Item::action("weld.symbol.delete", tr!("ui.weld.add_symbol"), "weld").with(json!({ "ids": deleted, "restore": true })));
    }
    items.push(new_weld_group_item("welds", &ids));
    let label = if ids.len() > 1 { tr!("ui.weld.to_bodies") } else { tr!("ui.weld.to_body") };
    items.push(weld_to_bodies_item(app, label, &ids));
    items.push(crate::weld_export::item(app, Some(&ids)));
    items.push(Item::sep());
    // (a name is one weld's own)
    items.push(Item::action("ui.rename", "Rename", "rename").key("F2").with(json!({ "weld": id })).on_if(ids.len() == 1));
    items.push(Item::action("ui.weldDelete", "Delete", "delete").key("Del").with(json!({ "welds": ids })));
    items
}

/// A review mark in words (T283).
fn review_label(mark: Option<solidcraft_engine::doc::weld::WeldReview>) -> &'static str {
    use solidcraft_engine::doc::weld::WeldReview;
    match mark {
        None => solidcraft_ui_text::tr_label("None"),
        Some(WeldReview::Draft) => tr!("ui.weld.review.draft"),
        Some(WeldReview::Checked) => tr!("ui.weld.review.checked"),
        Some(WeldReview::Approved) => tr!("ui.weld.review.approved"),
    }
}

pub(crate) fn test_label(result: solidcraft_engine::doc::weld::TestResult) -> &'static str {
    use solidcraft_engine::doc::weld::TestResult;
    match result {
        TestResult::Accepted => tr!("ui.weld.test.accepted"),
        TestResult::Rejected => tr!("ui.weld.test.rejected"),
        TestResult::Repaired => tr!("ui.weld.test.repaired"),
    }
}

/// Test Results ▸ VT, PT, MT, UT, RT ▸ Accepted, Rejected, Repaired: entered on `welds` with today's date (W71). The last
/// one of a single weld can be taken away; a report's number, a remark or another day are `weld.inspection`'s.
fn tests_item(welds: &[&solidcraft_engine::doc::weld::WeldRecord]) -> Item {
    use solidcraft_engine::doc::weld::{MAX_TESTS, NDT_METHODS, TestResult};
    let ids: Vec<u64> = welds.iter().map(|w| w.id).collect();
    let day = crate::revision_dialog::today();
    let date = format!("{:04}-{:02}-{:02}", day.year, day.month, day.day);
    let room = !welds.is_empty() && welds.iter().all(|w| w.tests.len() < MAX_TESTS);
    let of_method = |method: &&str| {
        let mut menu = Item::action("ui.group.weld_test_method", method, "weld");
        let result = |result: TestResult| {
            let test = json!({ "method": method, "result": result.name(), "date": date });
            Item::action("weld.inspection", test_label(result), "weld").with(json!({ "ids": ids, "test": test })).on_if(room)
        };
        menu.children = TestResult::ALL.map(result).into();
        menu
    };
    let mut menu = Item::action("ui.group.weld_tests", tr!("cmd.weld.inspection"), "weld");
    menu.children = NDT_METHODS.iter().map(of_method).collect();
    let last = if let [weld] = welds { weld.tests.len().checked_sub(1) } else { None };
    let take = Item::action("weld.inspection", tr!("ui.weld.test.take_last"), "weld");
    menu.children.push(take.with(json!({ "ids": ids, "at": last.unwrap_or_default() })).on_if(last.is_some()));
    menu
}

/// Review Mark ▸ None, Draft, Checked, Approved for `welds` (T283), the one they all have ticked.
fn review_item(welds: &[&solidcraft_engine::doc::weld::WeldRecord]) -> Item {
    use solidcraft_engine::doc::weld::WeldReview;
    let ids: Vec<u64> = welds.iter().map(|w| w.id).collect();
    let choice = |mark: Option<WeldReview>| {
        let params = json!({ "ids": ids, "review": mark.map_or("none", WeldReview::name) });
        let mut item = Item::action("weld.review", review_label(mark), "weld").with(params);
        item.checked = Some(!welds.is_empty() && welds.iter().all(|w| w.review == mark));
        item
    };
    let mut menu = Item::action("ui.group.weld_review", tr!("cmd.weld.review"), "weld");
    menu.children = std::iter::once(None).chain(WeldReview::ALL.map(Some)).map(choice).collect();
    menu
}

/// Convert to Body, or to Bodies, for those of welds `ids` that are not bodies yet (W78); greyed
/// out when none of them has a bead to convert. A suppressed one among them is told as left out.
fn weld_to_bodies_item(app: &SolveApp, label: &str, ids: &[u64]) -> Item {
    let converted = app.session.converted_welds();
    let left: Vec<_> = app.session.doc.welds.iter().filter(|w| ids.contains(&w.id) && !converted.contains(&w.id)).collect();
    let welds: Vec<u64> = left.iter().map(|w| w.id).collect();
    let mut item = Item::action("ui.weldToBodies", label, "body").with(json!({ "welds": welds }));
    item.enabled = left.iter().any(|w| !w.suppressed);
    item
}

/// New Group from welds `ids` in weld folder `folder` (W41): they leave their groups for it.
fn new_weld_group_item(folder: &str, ids: &[u64]) -> Item {
    let items: Vec<String> = ids.iter().map(u64::to_string).collect();
    Item::action("ui.groupSelected", "New Group", "folder").with(json!({ "component": 0, "folder": folder, "items": items }))
}

/// The menu of a weld folder's row (W41): the Welds folder, or the Annotations folder's weld
/// symbols. New Group, and the listing by type and size, on or off; the Welds folder's also
/// converts every weld to bodies (W78).
fn weld_folder_items(app: &SolveApp, folder: &str) -> Vec<Item> {
    let by_kind = app.tree.weld_kind_folders.contains(folder);
    let mut by = Item::action("ui.weldsByKind", "Group by Type and Size", "folder").with(json!({ "folder": folder }));
    by.checked = Some(by_kind);
    let by_status = folder == "welds" && app.tree.welds_by_status;
    let mut new = Item::action("ui.newGroup", "New Group", "folder").with(json!({ "component": 0, "folder": folder }));
    // the user's groups are not listed meanwhile
    new.enabled = !by_kind && !by_status;
    let grouped = welds_grouped_by(app, folder);
    by.checked = Some(grouped == Some(WeldGroupsBy::Kind));
    let mut items = vec![new, by];
    for (way, name, label) in
        [(WeldGroupsBy::Process, "process", tr!("ui.weld.group_by_process")), (WeldGroupsBy::Review, "review", tr!("ui.weld.group_by_review"))]
    {
        let mut item = Item::action("ui.weldsByKind", label, "folder").with(json!({ "folder": folder, "by": name }));
        item.checked = Some(grouped == Some(way));
        items.push(item);
    }
    if folder == "welds" {
        let mut status = Item::action("ui.weldsByStatus", tr!("ui.weld.group_by_status"), "folder");
        status.checked = Some(by_status);
        items.push(status);
        let ids: Vec<u64> = app.session.doc.welds.iter().map(|w| w.id).collect();
        items.push(Item::action(crate::weld_import::COMMAND, "Import Weld Points", "import"));
        items.push(weld_to_bodies_item(app, tr!("ui.weld.to_bodies"), &ids));
        items.push(crate::weld_export::item(app, None));
        items.extend(crate::dialogs_weld_library::menu_items(app));
        items.push(execution_class_item(app));
        // greyed out where the welds are W1 to Wn already, in the order they were made
        let mut order: Vec<(u64, u32)> = app.session.doc.welds.iter().map(|w| (w.id, w.number)).collect();
        order.sort_unstable();
        let in_order = order.iter().zip(1..).all(|((_, number), n)| *number == n);
        items.push(Item::action("weld.renumber", tr!("cmd.weld.renumber"), "weld").on_if(!in_order));
    }
    items
}

/// Rename Weld from the command search: the name box for the one weld picked, else what to do first is said.
pub(crate) fn rename_picked_weld(app: &mut SolveApp) {
    if let [weld] = selected_welds(app)[..] {
        let at = app.viewport.rect.map(|view| view.center()).unwrap_or_default();
        crate::context_menu::start_rename(app, crate::context_menu::RenameWhat::Weld(weld), at);
    } else {
        app.set_localized_status(tr!("ui.weld.rename_pick").to_string(), true);
    }
}

/// Execution Class ▸ None, EXC1 to EXC4: the design's class to EN 1090-2 (W43), one for all its welds, ticked.
fn execution_class_item(app: &SolveApp) -> Item {
    use solidcraft_engine::doc::weld::ExecutionClass;
    let choice = |label: &str, class: Option<ExecutionClass>| {
        let params = class.map_or_else(|| json!({ "clear": true }), |c| json!({ "class": c.name() }));
        let mut item = Item::action("weld.execution_class", label, "weld").with(params);
        item.checked = Some(app.session.doc.weld_execution_class == class);
        item
    };
    let mut menu = Item::action("ui.group.execution_class", tr!("cmd.weld.execution_class"), "weld");
    menu.children = vec![choice(solidcraft_ui_text::tr_label("None"), None)];
    menu.children.extend(ExecutionClass::ALL.map(|class| choice(class.name(), Some(class))));
    menu
}

/// One Symbol with Several Arrows for welds `ids` (W51), at the symbol of `id`, or Separate Symbols where they have one
/// already. None where their symbols are not the same (one symbol is for identical welds: ISO 2553:2019 4.6.2), or for
/// one weld without several spots.
fn one_symbol_item(app: &SolveApp, id: u64, ids: &[u64]) -> Option<Item> {
    let welds = &app.session.doc.welds;
    let with = |w: &solidcraft_engine::doc::weld::WeldRecord| w.symbol_place.and_then(|place| place.with);
    let own = welds.iter().find(|w| w.id == id)?;
    let host = with(own).filter(|host| welds.iter().any(|w| w.id == *host)).unwrap_or(id);
    let picked = || welds.iter().filter(|w| ids.contains(&w.id));
    let (label, joined) = if welds.iter().any(|w| with(w) == Some(host)) && picked().all(|w| w.id == host || with(w) == Some(host)) {
        (tr!("ui.weld.symbols_apart"), Vec::new())
    } else {
        let s = &own.settings;
        let spots = s.weld_type == "spot" && !s.spots_grouped && solidcraft_engine::doc::weld_symbol_place::spot_points(s).len() > 1;
        let others: Vec<u64> = picked().map(|w| w.id).filter(|other| *other != host).collect();
        if (others.is_empty() && !spots) || !picked().all(|w| w.same_symbol(own)) {
            return None;
        }
        (tr!("ui.weld.symbols_as_one"), if others.is_empty() { vec![id] } else { others })
    };
    Some(Item::action("weld.symbol.place", label, "weld").with(json!({ "id": host, "with": joined })))
}

/// A weld symbol's menu in the Annotations folder (W87): Suppress its weld, Show/Hide the symbol, Rename its weld (one
/// alone), Delete the symbol (the bead stays), for every picked weld when its weld is one of them.
pub fn weld_symbol_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let ids = welds_acted_on(app, id);
    let suppressed = ids.iter().all(|i| app.session.doc.welds.iter().any(|w| w.id == *i && w.suppressed));
    let mut items = vec![
        Item::action("weld.suppress", if suppressed { "Unsuppress" } else { "Suppress" }, "suppress")
            .with(json!({ "ids": ids, "suppressed": !suppressed })),
        weld_eye_item(app, "weld_symbols", &ids),
        other_weld_eye_item(app, "welds", &ids),
        new_weld_group_item("weld_symbols", &ids),
        Item::sep(),
        Item::action("ui.rename", "Rename", "rename").key("F2").with(json!({ "weld": id })).on_if(ids.len() == 1),
        Item::action("weld.symbol.delete", "Delete", "delete").with(json!({ "ids": ids })),
    ];
    // (after New Group)
    if let Some(item) = one_symbol_item(app, id, &ids) {
        items.insert(4, item);
    }
    items
}

fn analysis_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    let mut planes: Vec<solidcraft_engine::SectionPlane> = app.session.section.iter().chain(&app.session.section_hidden).copied().collect();
    planes.sort_unstable_by_key(|c| c.id);
    let saved: Vec<String> = app.session.doc.saved_sections.iter().map(|s| s.name.clone()).collect();
    if planes.is_empty() && saved.is_empty() {
        return;
    }
    let folder_shown = app.session.section_folder.is_none();
    let picked = crate::section_look_at::picked(app).cloned();
    let key = "analysis";
    let start_open = rows_start_open(app);
    let open = is_open(app, key, start_open);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            eye: (!planes.is_empty()).then_some(folder_shown),
            icon: "folder",
            label: "Analysis",
            dim: !folder_shown,
            ..Default::default()
        },
    );
    if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if r.eye {
        set_analysis_shown(app, !folder_shown);
    }
    if let Some(p) = r.secondary {
        acts.menu = Some((p, Target::Analysis));
    }
    if !open {
        return;
    }
    for name in saved {
        let shown = saved_section_shown(app, &name);
        let key = format!("saved_section:{name}");
        let stale = app
            .session
            .doc
            .saved_sections
            .iter()
            .find(|s| s.name == name)
            .and_then(|s| s.planes.iter().filter_map(|p| p.attachment.as_ref()).find(|a| a.stale))
            .map(|a| crate::ui_kit::StatusTip {
                head: app.session.section_support_label(&a.support),
                warning: Some(tr!("section.stale").into()),
                ..Default::default()
            });
        let r = node_row(
            rows,
            Spec { key: &key, item: true, class: class::SECTION, ..Default::default() },
            Row {
                depth: depth + 1,
                eye: Some(shown),
                icon: "section",
                label: &name,
                name: true,
                rename: true,
                dim: !shown || !folder_shown,
                selected: matches!(&picked, Some(crate::section_look_at::Section::Saved(on)) if *on == name),
                status: stale.as_ref().map(|_| Status::Warning),
                status_tip: stale.as_ref(),
                ..Default::default()
            },
        );
        if r.eye {
            set_saved_section_shown(app, &name, !shown);
        } else if r.slow_rename {
            start_inline_rename(app, crate::context_menu::RenameWhat::SavedSection(name.clone()), r.name_at());
        } else if r.double {
            crate::dialogs::edit_saved_section(app, &name);
        } else if r.clicked {
            crate::section_look_at::pick(app, crate::section_look_at::Section::Saved(name.clone()));
        }
        if r.clicked {
            app.tree.picked_named = Some(crate::context_menu::RenameWhat::SavedSection(name.clone()));
        }
        inline_rename(app, rows.ui(), r.name_at(), &name);
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::SavedSection { name }));
        }
    }
    let unsaved: Vec<_> = planes.into_iter().filter(|c| crate::dialogs::saved_section_of(app, c).is_none()).collect();
    for c in unsaved {
        let id = c.id;
        let shown = section_plane_shown(app, id);
        let label = section_row_label(id);
        let plane_key = format!("section_plane:{id}");
        let r = node_row(
            rows,
            Spec { key: &plane_key, item: true, class: class::SECTION, ..Default::default() },
            Row {
                depth: depth + 1,
                eye: Some(shown),
                icon: "section",
                label: &label,
                dim: !shown || !folder_shown,
                selected: picked == Some(crate::section_look_at::Section::Plane(id)),
                ..Default::default()
            },
        );
        if r.eye {
            set_section_shown(app, id, !shown);
        }
        if r.double {
            crate::dialogs::edit_section_plane(app, Some(id));
        } else if r.clicked {
            crate::section_look_at::pick(app, crate::section_look_at::Section::Plane(id));
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::Section { plane: id }));
        }
    }
}

/// The eye is on only if every plane saved as visible cuts now or returns with
/// the Analysis folder. A removed plane is absent from both live lists.
pub fn saved_section_shown(app: &SolveApp, name: &str) -> bool {
    let s = &app.session;
    let Some(saved) = s.doc.saved_sections.iter().find(|x| x.name == name) else { return false };
    let mut visible = saved.planes.iter().filter(|p| !p.hidden).peekable();
    visible.peek().is_some()
        && visible.all(|p| {
            s.section.iter().chain(&s.section_hidden).any(|c| {
                // A slot can be reused. Attached planes follow their source even when
                // the view moves a part away from its position in the design.
                let matches = match s.section_sources.get(&c.id) {
                    Some(&source) => p.attachment.is_some() && source == (saved.id, p.id) && s.section_slices.get(&c.id).copied() == p.slice,
                    None => p.attachment.is_none() && crate::dialogs::same_plane(app, c, p),
                };
                matches && section_plane_shown(app, c.id)
            })
        })
}

/// Show a saved section beside the planes on show, or take its planes out of the section.
pub fn set_saved_section_shown(app: &mut SolveApp, name: &str, shown: bool) {
    if shown {
        if let Err(why) = app.run("inspect.section.show", json!({ "section": name, "add": true })) {
            app.set_status(why, true);
        }
        return;
    }
    for c in crate::dialogs::saved_section_planes(app, name) {
        drop(app.run("inspect.section", json!({ "remove": c.id })));
    }
}

/// Delete a saved section, and take its planes out of the section.
pub fn delete_saved_section(app: &mut SolveApp, name: &str) {
    if let Err(why) = app.run("inspect.section.delete", json!({ "section": name })) {
        app.set_status(why, true);
    }
}

/// Keep one plane of the section as a saved section, named "Section N" (the first number free),
/// and give back the name to rename it.
pub fn save_section_plane(app: &mut SolveApp, plane: u64) -> Option<String> {
    let name = crate::dialogs::next_section_name(app, Some(plane));
    if let Err(why) = app.run("inspect.section.save", json!({ "name": name, "plane": plane })) {
        app.set_status(why, true);
        return None;
    }
    app.tree.collapsed.remove("analysis");
    app.tree.expanded.insert("analysis".into());
    Some(name)
}

/// The menu of a saved section's row.
pub fn saved_section_items(app: &SolveApp, name: &str) -> Vec<Item> {
    let shown = saved_section_shown(app, name);
    vec![
        Item::action("ui.editSavedSection", "Edit Section Analysis", "section").with(json!({ "section": name })),
        Item::action("ui.lookAt", "Look At", "lookat").with(json!({ "section": name })),
        Item::sep(),
        Item::action("ui.rename", "Rename", "rename").key("F2").with(json!({ "section": name })),
        Item::action("ui.deleteSavedSection", "Delete", "delete").with(json!({ "section": name })),
        Item::sep(),
        Item::action("ui.savedSectionVisible", "Show/Hide", "eye").key("V").with(json!({ "section": name, "visible": !shown })),
    ]
}

/// A section plane's row in the Analysis folder (`row:Section 2`; shown translated).
pub fn section_row_label(id: u64) -> String {
    format!("Section {id}")
}

/// Whether a section plane's own eye is open: it cuts, or it comes back with the hidden Analysis
/// folder.
pub(crate) fn section_plane_shown(app: &SolveApp, id: u64) -> bool {
    app.session.section.iter().any(|c| c.id == id) || app.session.section_folder.as_ref().is_some_and(|back| back.contains(&id))
}

/// Show or hide one section plane (its eye); while the Analysis folder is hidden, whether it
/// comes back with it.
pub fn set_section_shown(app: &mut SolveApp, id: u64, shown: bool) {
    drop(app.run("inspect.section", if shown { json!({ "show": id }) } else { json!({ "hide": id }) }));
}

/// Hide the Analysis folder (the planes on show) or show it again (the planes it hid).
pub fn set_analysis_shown(app: &mut SolveApp, shown: bool) {
    drop(app.run("inspect.section", json!({ "folder": shown })));
}

/// The Analysis folder's menu: its eye, and turning the whole section off, hidden planes too.
pub fn analysis_items(app: &SolveApp) -> Vec<Item> {
    let any = !app.session.section.is_empty() || !app.session.section_hidden.is_empty();
    vec![
        Item::action("ui.analysisVisible", "Show/Hide", "eye").on_if(any),
        Item::sep(),
        Item::action("ui.unsection", "Turn Off Section View", "section").on_if(any),
    ]
}

/// The menu of a section plane's row.
pub fn section_items(app: &SolveApp, plane: u64) -> Vec<Item> {
    let visible = section_plane_shown(app, plane);
    vec![
        Item::action("ui.editSection", "Edit Section Analysis", "section").with(json!({ "plane": plane })),
        Item::action("ui.lookAt", "Look At", "lookat").with(json!({ "section": plane })),
        Item::action("ui.saveSection", "Save", "section").with(json!({ "plane": plane })),
        Item::sep(),
        Item::action("ui.removeSectionPlane", "Delete", "delete").with(json!({ "plane": plane })),
        Item::sep(),
        Item::action("ui.sectionVisible", "Show/Hide", "eye").key("V").with(json!({ "plane": plane, "visible": !visible })),
    ]
}

/// The Canvases folder's tree key (`Visibility::hidden_folders`).
pub const CANVASES: &str = "c0/canvases";

/// The Canvases folder (reference images) with an eye per canvas.
fn canvas_rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    let mut canvases: Vec<(ObjectId, String, bool, bool)> =
        app.session.doc.canvases.iter().map(|c| (c.id, c.name.clone(), c.visible, c.locked)).collect();
    let searching = app.tree.search.on();
    if let Some(hits) = app.tree.search.hits() {
        canvases.retain(|c| hits.canvas(c.0));
    }
    if canvases.is_empty() {
        return;
    }
    let key = "canvases";
    let start_open = rows_start_open(app);
    let open = is_open(app, key, start_open);
    // The folder's eye is its own: each canvas keeps its eye while the folder hides them all.
    let shown = !app.session.folder_hidden(CANVASES);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(shown), icon: "folder", label: "Canvases", dim: !shown || searching, ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if r.eye {
        // Alt-click (Option on macOS) shows or hides every canvas in the folder (#29121).
        if rows.ui().input(|i| i.modifiers.alt) {
            toggle_canvases_folder(app);
        } else {
            toggle_folder(app, CANVASES);
        }
    }
    if let Some(p) = r.secondary {
        acts.menu = Some((p, Target::Folder { component: 0, folder: "canvases".into(), scope: "c0".into() }));
    }
    if !open {
        return;
    }
    for (id, name, visible, locked) in canvases {
        let selected = app.tree.picked_canvases.contains(&id);
        let badges: &[&str] = if locked { &["lock"] } else { &[] };
        let canvas_key = format!("canvas:{id}");
        let emphasis = app.tree.search.hits().and_then(|h| h.span(&name));
        let canvas = app.session.doc.canvases.iter().find(|c| c.id == id);
        let lost = canvas.and_then(|c| crate::browser_canvas::lost_frame(&app.session.doc, c));
        let lost = lost.map(|why| crate::ui_kit::StatusTip { warning: Some(why), ..Default::default() });
        let r = node_row(
            rows,
            Spec { key: &canvas_key, item: true, class: class::CANVAS, ..Default::default() },
            Row {
                depth: depth + 1,
                eye: Some(visible),
                icon: "canvas",
                label: &name,
                name: true,
                rename: true,
                selected,
                dim: !visible || !shown,
                emphasis,
                badges,
                status: lost.as_ref().map(|_| Status::Warning),
                status_tip: lost.as_ref(),
                ..Default::default()
            },
        );
        if r.eye {
            let _ = app.run("canvas.edit", json!({ "canvas": id, "visible": !visible }));
        }
        if r.clicked {
            if r.slow_rename {
                app.tree.picked_canvases = vec![id];
            } else {
                if r.keyed || !rows.ui().input(|i| i.modifiers.command || i.modifiers.ctrl) {
                    app.tree.picked_canvases.clear();
                    app.tree.picked_components.clear();
                    app.tree.picked_joints.clear();
                    let _ = app.run("select.clear", json!({}));
                }
                // A plain click on the picked canvas unpicks it; an arrow key moving onto it picks it.
                if selected && !r.keyed {
                    app.tree.picked_canvases.retain(|c| *c != id);
                } else if !app.tree.picked_canvases.contains(&id) {
                    app.tree.picked_canvases.push(id);
                }
            }
        }
        if r.slow_rename {
            start_inline_rename(app, crate::context_menu::RenameWhat::Canvas(id), r.name_at());
        } else if r.double && locked {
            app.set_status(tr!("browser.canvas_locked"), true);
        } else if r.double {
            app.tree.canvas_panel = Some(CanvasPanel::new(app, id, false));
        }
        inline_rename(app, rows.ui(), r.name_at(), &name);
        if let Some(p) = r.secondary {
            // A right-click outside the picked canvases picks its canvas alone, as on a joint.
            if !selected {
                let_go_of_picks(app);
                app.tree.picked_components.clear();
                let _ = app.run("select.clear", json!({}));
                app.tree.picked_canvases = vec![id];
            }
            acts.menu = Some((p, Target::Canvas { id }));
        }
    }
}

/// The menu of a point cloud.
pub fn point_cloud_items(app: &SolveApp, id: ObjectId) -> Vec<Item> {
    point_clouds::items(app, id)
}

/// The menu of a canvas.
pub fn canvas_items(app: &SolveApp, id: ObjectId) -> Vec<Item> {
    let canvas = app.session.doc.canvases.iter().find(|c| c.id == id);
    // A locked canvas (#12310) is not moved, calibrated or deleted until it is unlocked.
    let locked = canvas.is_some_and(|c| c.locked);
    let why = locked.then(|| tr!("browser.canvas_locked").to_string());
    // An anchored canvas is placed by its sketch's points: change the sketch instead.
    let follows = canvas
        .filter(|c| c.anchor.is_some())
        .map(|c| crate::browser_canvas::lost_frame(&app.session.doc, c).unwrap_or_else(|| tr!("browser.canvas_anchored").to_string()));
    let placed = why.clone().or(follows);
    // Delete takes every canvas picked when this one is among them; a locked one stays.
    let picked = &app.tree.picked_canvases;
    let mut doomed = vec![id];
    if picked.contains(&id) {
        doomed = picked.clone();
    }
    doomed.retain(|d| app.session.doc.canvases.iter().any(|c| c.id == *d && !c.locked));
    // Show/Hide and Lock take the same canvases, locked ones with them.
    let set: Vec<_> = app.session.doc.canvases.iter().filter(|c| c.id == id || picked.contains(&id) && picked.contains(&c.id)).collect();
    let (show, lock) = (!set.iter().any(|c| c.visible), !set.iter().all(|c| c.locked));
    let set: Vec<ObjectId> = set.iter().map(|c| c.id).collect();
    vec![
        Item::action("ui.editCanvas", "Edit Canvas", "canvas").with(json!({ "canvas": id })).off_because(why.clone()),
        Item::action("ui.calibrateCanvas", "Calibrate", "measure").with(json!({ "canvas": id })).off_because(placed.clone()),
        Item::action("ui.straightenCanvas", "Straighten", "canvas").with(json!({ "canvas": id })).off_because(placed.clone()),
        Item::action("canvas.frame_sketch", "Frame Sketch", "canvas").with(json!({ "canvas": id })).off_because(placed),
        Item::action("canvas.to_sketch", "Canvas to Sketch", "canvas").with(json!({ "canvas": id })),
        Item::action("ui.traceCanvasRegion", "Trace Region...", "canvas").with(json!({ "canvas": id })),
        Item::sep(),
        Item::action("ui.delete", "Delete", "delete").with(json!({ "canvases": doomed })).off_because(why.filter(|_| doomed.is_empty())),
        Item::action("ui.rename", "Rename", "rename").key("F2").with(json!({ "canvas": id })),
        Item::action("ui.canvasLocked", if lock { "Lock" } else { "Unlock" }, "ground").with(json!({ "canvases": set, "locked": lock })),
        Item::sep(),
        Item::action("ui.canvasVisible", "Show/Hide", "eye").key("V").with(json!({ "canvases": set, "visible": show })),
    ]
}

/// Editing a canvas (position, size, angle, opacity, flip), calibrating it (two points on
/// the image and their true distance) or straightening it (two points along an edge of the
/// image and the direction that edge should have, #11989). Live edits of one opening are one
/// undo step. Tracing a region (#20798) takes one click on the image and a colour tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CanvasGripKind {
    Move,
    Scale,
    Rotate,
    Opacity,
    FlipH,
    FlipV,
    StretchX,
    StretchY,
}

#[derive(Clone, Debug)]
pub(crate) struct CanvasEditDrag {
    pub(crate) kind: CanvasGripKind,
    /// The design when the grip was pressed: the drag's one undo step holds it, so the step is
    /// found by this, not by the undo stack's length (which stays at its limit when full).
    pub(crate) start: std::sync::Arc<Document>,
    /// The history's length once the drag has made its undo step. The step is the drag's only
    /// while the history has this length and its newest step holds `start`: an earlier edit that
    /// left the design as it was (hiding a body) holds `start` too, one step further down.
    pub(crate) step: Option<usize>,
    /// The redo steps at the press, put back when Esc cancels the drag.
    pub(crate) redo: Vec<solidcraft_engine::Snapshot>,
    pub(crate) pointer: [f64; 2],
    pub(crate) center: [f64; 2],
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) angle: f64,
}

#[derive(Clone, Debug)]
pub struct CanvasPanel {
    pub canvas: ObjectId,
    pub calibrate: bool,
    pub straighten: bool,
    /// Trace Region: a click on the image picks the region (`points`), then Trace runs
    /// `canvas.to_sketch` there.
    pub trace: bool,
    /// Trace Region: the points picked, in mm on the canvas plane. A click replaces them, Ctrl+click
    /// adds one; Trace takes the union of their regions.
    pub points: Vec<[f64; 2]>,
    /// Trace Region: how far a colour may differ from the clicked one (percent, 0 to 100).
    pub tolerance: f64,
    /// Trace Region: the card shares one tolerance by default and can edit each region separately.
    pub(crate) trace_state: crate::browser_canvas::TraceState,
    /// Where the undo history was when the panel opened, or after its last drag on the image.
    pub(crate) start: crate::undo_merge::GestureStart,
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub distance: f64,
    /// Straighten: the line A–B becomes horizontal (`0`), vertical (`1`) or `angle` (`2`).
    pub direction: usize,
    /// Straighten: the direction for `direction == 2`, in degrees.
    pub angle: f64,
    /// Next viewport click sets Point A (`0`) or Point B (`1`) (#9108).
    pub next: u8,
    /// Calibration marker currently dragged with the primary pointer.
    pub(crate) dragging: Option<u8>,
    /// Direct manipulation active while Edit Canvas is open.
    pub(crate) edit_drag: Option<CanvasEditDrag>,
    /// A click on the image has set Point B: Straighten's hint then asks for the direction and
    /// the Straighten button rather than for Point A again (#11989).
    pub picked_both: bool,
}

impl CanvasPanel {
    pub fn new(app: &SolveApp, canvas: ObjectId, calibrate: bool) -> Self {
        // Calibration starts from the image's left and right edge midpoints.
        let (a, b, d) = app
            .session
            .doc
            .canvases
            .iter()
            .find(|c| c.id == canvas)
            .map(|c| ([c.center.x - c.width / 2.0, c.center.y], [c.center.x + c.width / 2.0, c.center.y], c.width))
            .unwrap_or(([0.0, 0.0], [100.0, 0.0], 100.0));
        CanvasPanel {
            canvas,
            calibrate,
            straighten: false,
            trace: false,
            points: Vec::new(),
            tolerance: 20.0,
            trace_state: Default::default(),
            start: crate::undo_merge::GestureStart::of(&app.session.undo),
            a,
            b,
            distance: d,
            direction: 0,
            angle: 0.0,
            next: 0,
            dragging: None,
            edit_drag: None,
            picked_both: false,
        }
    }

    /// The Straighten card: pick two points along an edge of the image, then the direction.
    pub fn straighten(app: &SolveApp, canvas: ObjectId) -> Self {
        CanvasPanel { straighten: true, ..CanvasPanel::new(app, canvas, false) }
    }

    /// The Trace Region card: click the shape to trace, set the tolerance, then Trace.
    pub fn trace(app: &SolveApp, canvas: ObjectId) -> Self {
        CanvasPanel { trace: true, ..CanvasPanel::new(app, canvas, false) }
    }

    /// Does a click on the image set Point A or B (Calibrate and Straighten)?
    pub fn picks_points(&self) -> bool {
        self.calibrate || self.straighten
    }

    /// The direction, in degrees, Straighten turns the line A–B to.
    pub fn target_angle(&self) -> f64 {
        match self.direction {
            0 => 0.0,
            1 => 90.0,
            _ => self.angle,
        }
    }
}

/// Whether an open dialog has an input that takes bodies, i.e. whether clicking a component row
/// could pick into it. Asked *before* building a component's body list: for the design that list
/// is every body of the design (56,100 names on a large assembly), and nothing uses it otherwise.
fn dialog_takes_bodies(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| d.inputs.iter().any(|i| i.accept & crate::selection::BODIES != 0))
}

/// Does the open dialog's active input take bodies (Combine's target and tools, #4452;
/// Move/Copy's bodies, #4771; Shell's Faces/Body for a closed hollow, #794)? Then a body
/// clicked in the Browser goes there, as a click on it in the view does, rather than
/// replacing the selection: overlapping bodies are often only told apart in the Browser.
fn dialog_takes_body(app: &SolveApp) -> bool {
    app.dialog.as_ref().and_then(|d| d.active_input()).is_some_and(|i| i.accept & crate::selection::BODIES != 0)
}

/// Offer a plain click on a Browser or History sketch to the active input. Profile inputs take
/// the drawn profiles and path inputs take the curves. Otherwise the click selects as usual.
pub(crate) fn pick_sketch_into_dialog(app: &mut SolveApp, id: u64) -> bool {
    if app.applying.is_some() {
        return false;
    }
    let Some(mut d) = app.dialog.take() else { return false };
    let taken = d.pick_sketch(&app.session, id);
    app.dialog = Some(d);
    taken
}

/// Offer a plain click on a sketch pattern's row to the open dialog, whose Profiles take the
/// profiles of its sources and copies. Otherwise the click selects as usual.
pub(crate) fn pick_pattern_into_dialog(app: &mut SolveApp, sketch: u64, pattern: &str) -> bool {
    if app.applying.is_some() {
        return false;
    }
    let Some(mut d) = app.dialog.take() else { return false };
    let taken = d.pick_sketch_pattern(&app.session, sketch, pattern);
    app.dialog = Some(d);
    taken
}

/// Selecting an item in the Browser while a dialog is open gives the keyboard back from any
/// dialog value field so shortcuts such as Show/Hide (`V`) act on the selection instead of
/// typing into that field (#35034).
fn release_dialog_value_focus(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(d) = app.dialog.as_mut() {
        d.focus = false;
        d.restore_value_focus = false;
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
    }
}

/// Browser picks go only into compatible active dialog inputs. Outside a dialog, planes and
/// axes become the selection; body rows use the ordinary Ctrl/Shift-aware selection path.
fn pick_from_browser(app: &mut SolveApp, x: Sel, how: Option<&How>) {
    // The chat's picker takes a body into Bodies whichever list is active (#11318).
    if let (Sel::Body { .. }, Some(d)) = (&x, app.dialog.as_mut()) {
        d.activate_input_taking(crate::selection::BODIES);
    }
    if let Sel::Body { name } = &x
        && dialog_takes_body(app)
        && let Some(mut d) = app.dialog.take()
    {
        let pick = if d.takes_components() {
            crate::dialogs::occurrence_path_of_body(&app.session, name).map(|path| Sel::Occurrence { path })
        } else {
            Some(x)
        };
        if let Some(pick) = pick {
            d.pick(&app.session, pick);
        }
        app.dialog = Some(d);
        return;
    }
    if let Sel::Axis { name, feature } = &x
        && app.dialog.is_none()
        && crate::tools::pick_axis_from_browser(app, name, *feature)
    {
        return;
    }
    let hit = match &x {
        Sel::Plane { name, feature } => crate::viewport::Hit::Plane { name: name.clone(), point: cad_values::Vec3::ZERO, feature: *feature },
        Sel::Axis { name, feature } => crate::viewport::Hit::Axis { name: name.clone(), feature: *feature },
        Sel::ConstructionPoint { name, feature } => crate::viewport::Hit::ConstructionPoint { name: name.clone(), feature: *feature },
        Sel::Vertex { body, point } if body.is_empty() => crate::viewport::Hit::Vertex { body: String::new(), point: *point },
        _ => return,
    };
    if let Some(mut d) = app.dialog.take() {
        if let Some(sel) = d.candidate(&app.session, &hit) {
            if matches!(how, Some(How::Toggle | How::Range(_) | How::RangeAdd(_))) {
                d.prepare_add_pick(&app.session, &sel);
            }
            d.pick(&app.session, sel);
        }
        app.dialog = Some(d);
        return;
    }
    if !matches!(how, Some(How::Toggle | How::RangeAdd(_))) {
        let_go_of_picks(app);
    }
    let _ = app.run("select.set", json!({ "items": [x] }));
}

/// One item of a component folder.
struct Entry {
    /// The highlight lookup key, owned once with the cached row.
    thing: Thing,
    /// The browser key (body name, or the feature id of a sketch or plane).
    key: String,
    /// The key in [`TreeState`] row order (`b:`, `s:`, `p:`).
    row_key: String,
    patterns: Option<String>,
    label: String,
    icon: &'static str,
    /// The tooltip's message id, if the row has one ([`Row::tip`]).
    tip: Option<&'static str>,
    visible: bool,
    selected: bool,
    color: Option<Color32>,
    /// A sketch's solve state: its icon's colour and its tooltip (#7245).
    sketch_state: Option<crate::sketch_state::SketchState>,
    locked: bool,
    sel: Option<Sel>,
    target: Option<Target>,
    /// Bodies lit when the row is hovered.
    bodies: Vec<String>,
    /// A body whose import found flaws in its part: the row's tooltip says what they are, and its
    /// warning mark that some remain.
    defect: Option<crate::ui_kit::StatusTip>,
}

impl Entry {
    fn body(app: &SolveApp, b: &solidcraft_engine::doc::ModelBody, world: String) -> Self {
        let form_editing = crate::forms_prototype::editing(app) == Some(b.feature);
        // A mesh body (an imported STL, 3MF, OBJ, …) has no faces to model on; an open shell is a
        // surface body, not a solid.
        let (icon, tip) = if b.body.is_mesh() {
            ("mesh_body", "ui.body_kind_mesh")
        } else if b.is_surface() {
            ("surface", "ui.body_kind_surface")
        } else {
            ("body", "ui.body_kind_solid")
        };
        Self {
            thing: Thing::Body(world.clone()),
            key: b.name.clone(),
            row_key: format!("b:{world}"),
            patterns: None,
            // A part the modelling kernel refuses says so (Repair Part is in its menu). A body of
            // the Form open in Form mode reads "(editing)", as an open sketch's row does.
            label: if b.body.smlib_refused().is_some() {
                tr!("browser.needs_repair", name = &b.name)
            } else if form_editing {
                tr!("browser.sketch_editing", name = &b.name)
            } else {
                b.name.clone()
            },
            icon,
            tip: Some(tip),
            visible: app.body_visible(&world),
            selected: form_editing || app.session.selection.iter().any(|s| matches!(s, Sel::Body { name } if name == &world)),
            color: b
                .body
                .smlib_refused()
                .map(|_| Tokens::get().warning)
                .or_else(|| form_editing.then(|| crate::workspace::tab_accent(&Tokens::get(), "FORM").color)),
            sketch_state: None,
            locked: app.session.visibility.locked_bodies.contains(&world),
            sel: Some(Sel::Body { name: world.clone() }),
            target: Some(Target::Body { name: world.clone() }),
            bodies: vec![world],
            defect: crate::browser_defects::body_tip(&app.session.model, b),
        }
    }

    fn sketch(app: &SolveApp, f: &solidcraft_engine::doc::Feature) -> Self {
        let t = Tokens::get();
        let active = app.session.active_sketch == Some(f.id);
        let sketch_state = app.session.model.state().sketch(f.id).map(crate::sketch_state::SketchState::of);
        let lost = app.session.model.result(f.id).is_some_and(|result| result.error.is_some())
            && matches!(app.session.doc.sketch_face_attachment(f.id, &app.session.model), solidcraft_engine::doc::FaceAttachmentStatus::Lost { .. });
        Self {
            key: f.id.to_string(),
            row_key: format!("s:{}", f.id),
            thing: Thing::Sketch(f.id),
            // A sketch's patterns and projections fold under it.
            patterns: (crate::sketch_pattern_tree::has_patterns(app, f.id)
                || crate::sketch_link_tree::has_links(app, f.id)
                || crate::sketch_group_tree::has_groups(app, f.id))
            .then(|| format!("s:{}/patterns", f.id)),
            label: if lost {
                tr!("browser.sketch_attachment_lost", name = &crate::i18n::tr_name(&f.name))
            } else if active {
                tr!("browser.sketch_editing", name = &crate::i18n::tr_name(&f.name))
            } else {
                f.name.clone()
            },
            icon: "sketch",
            tip: None,
            visible: sketch_visible(app, f.id),
            selected: active || app.session.selection.iter().any(|s| matches!(s, Sel::Feature { id } if *id == f.id)),
            color: if lost { Some(t.error) } else { active.then_some(t.sketch_accent) },
            sketch_state,
            locked: false,
            sel: Some(Sel::Feature { id: f.id }),
            target: Some(Target::Sketch { id: f.id }),
            bodies: Vec::new(),
            defect: None,
        }
    }

    fn plane(app: &SolveApp, f: &solidcraft_engine::doc::Feature) -> Self {
        let sel = solidcraft_engine::browser_find::construction_sel(f);
        let thing = match &sel {
            Sel::Axis { name, .. } => Thing::Axis(name.clone()),
            Sel::ConstructionPoint { name, .. } => Thing::Point(name.clone()),
            _ => Thing::Plane(f.name.clone()),
        };
        Self {
            key: f.id.to_string(),
            row_key: format!("p:{}", f.id),
            thing,
            patterns: None,
            label: f.name.clone(),
            icon: crate::timeline::icon_of(&f.kind),
            tip: None,
            visible: !app.session.visibility.hidden_origin.contains(&f.name),
            selected: app.session.selection.contains(&sel),
            color: None,
            sketch_state: None,
            locked: false,
            sel: Some(sel),
            target: Some(Target::Plane { id: f.id }),
            bodies: Vec::new(),
            defect: None,
        }
    }

    fn is_visible(&self, app: &SolveApp, path: Option<&[u64]>) -> bool {
        match &self.sel {
            Some(Sel::Body { name }) => !app.session.visibility.hidden_bodies.contains(name),
            Some(Sel::Feature { id }) => sketch_visible_at(app, *id, path),
            // Construction planes, axes and points alike: the rows are cached per evaluation, and a
            // visibility change (an eye, Show/Hide Reference Geometry) evaluates nothing.
            Some(Sel::Plane { name, .. } | Sel::Axis { name, .. } | Sel::ConstructionPoint { name, .. }) => {
                !app.session.visibility.hidden_origin.contains(name)
            }
            _ => self.visible,
        }
    }

    fn is_selected(&self, app: &SolveApp) -> bool {
        // What Move/Copy moves shows selected too: a click on it takes it out of the move.
        self.sel.as_ref().is_some_and(|s| {
            app.session.selection.contains(s)
                || matches!(s, Sel::Feature { id } if app.session.active_sketch == Some(*id))
                || crate::dialogs_move::picked(app, s)
                || (matches!(s, Sel::Feature { .. }) && app.dialog.as_ref().is_some_and(|d| d.items().contains(s)))
        })
    }
}

/// What a drag of a component folder's rows carries in the panel: the folder, and its items or
/// groups.
#[derive(Clone, Debug)]
struct ItemDrag {
    comp: u64,
    folder: &'static str,
    keys: Vec<String>,
    /// Groups dragged by their rows (alone: a drag carries items or groups).
    groups: Vec<ObjectId>,
}

impl ItemDrag {
    /// What is dragged, as the browser commands name it.
    fn entries(&self) -> Vec<BrowserEntry> {
        self.keys.iter().map(|k| BrowserEntry::item(k)).chain(self.groups.iter().map(|g| BrowserEntry::Group(*g))).collect()
    }
}

/// Selected placements to move, each identified through its exact occurrence path.
#[derive(Clone, Debug)]
struct PlacementDrag {
    paths: Vec<Vec<u64>>,
}

/// The items of a component folder, in model order.
fn entries(app: &SolveApp, comp: u64, folder: &str) -> Vec<Entry> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    match folder {
        "bodies" => model_body_indices(app, comp)
            .into_iter()
            .filter_map(|i| state.bodies.get(i))
            .filter(|b| !app.session.body_removed_later(&b.name))
            .map(|b| Entry::body(app, b, b.name.clone()))
            .collect(),
        "sketches" => model_feature_indices(app, comp, true).into_iter().filter_map(|i| doc.features.get(i)).map(|f| Entry::sketch(app, f)).collect(),
        _ => model_feature_indices(app, comp, false).into_iter().filter_map(|i| doc.features.get(i)).map(|f| Entry::plane(app, f)).collect(),
    }
}

/// A folder's rows in browser order (see `Document::ordered_entries`), then the items in no list
/// in their natural order. A group's rows are ordered the same way by its own list. `prefix` is
/// the scope the groups' tree keys start with.
fn arrange(doc: &solidcraft_engine::doc::Document, comp: u64, folder: &str, prefix: &str, all: Vec<Entry>) -> Vec<cache::Row> {
    use cache::Row;
    use solidcraft_engine::doc::BrowserEntry;
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::with_capacity(all.len());
    for (i, e) in all.iter().enumerate() {
        index.entry(e.key.clone()).or_insert(i);
    }
    let mut pool: Vec<Option<Entry>> = all.into_iter().map(Some).collect();
    let mut take = |key: &str| index.get(key).and_then(|i| pool[*i].take()).map(|e| Row::Item(Box::new(e)));
    fn build(
        doc: &solidcraft_engine::doc::Document,
        comp: u64,
        folder: &str,
        prefix: &str,
        id: ObjectId,
        left: usize,
        take: &mut dyn FnMut(&str) -> Option<Row>,
    ) -> Option<cache::Group> {
        let g = doc.browser_group(id)?;
        let mut rows = Vec::new();
        for e in doc.ordered_entries(comp, folder, Some(id)) {
            match e {
                BrowserEntry::Item(k) => rows.extend(take(&k)),
                BrowserEntry::Group(c) if left > 0 => rows.extend(build(doc, comp, folder, prefix, c, left - 1, take).map(Row::Group)),
                BrowserEntry::Group(_) => {}
            }
        }
        let count = rows.iter().map(Row::count).sum();
        Some(cache::Group { id, key: format!("{prefix}/g{id}"), label: g.name.clone(), count, rows })
    }
    let order = doc.ordered_entries(comp, folder, None);
    // Groups first, so an item in a group is never also listed loose.
    let mut groups: std::collections::HashMap<ObjectId, cache::Group> = std::collections::HashMap::new();
    for e in &order {
        if let BrowserEntry::Group(id) = e {
            groups.extend(build(doc, comp, folder, prefix, *id, solidcraft_engine::doc::MAX_GROUP_NESTING, &mut take).map(|g| (*id, g)));
        }
    }
    let mut rows = Vec::new();
    for e in order {
        match e {
            BrowserEntry::Group(id) => rows.extend(groups.remove(&id).map(Row::Group)),
            BrowserEntry::Item(k) => rows.extend(take(&k)),
        }
    }
    rows.extend(pool.into_iter().flatten().map(|e| Row::Item(Box::new(e))));
    rows
}

/// Show or hide items of a folder, through `browser.visibility` so each is an undo step (#2219).
fn set_visible(app: &mut SolveApp, folder: &str, items: &[&Entry], on: bool) {
    for e in items {
        match folder {
            "bodies" => {
                if !e.bodies.is_empty() {
                    let _ = app.run("browser.visibility", json!({ "items": e.bodies.clone(), "visible": on }));
                }
            }
            "sketches" => {
                if let Ok(id) = e.key.parse() {
                    set_sketch_visible(app, id, on);
                }
            }
            _ => {
                // A construction item goes by its feature id: its name may also be a body's (#28152).
                let item = e.key.parse::<u64>().map_or_else(|_| json!(e.label), |id| json!(id));
                let _ = app.run("browser.visibility", json!({ "items": [item], "visible": on }));
            }
        }
    }
}

fn folder_label(folder: &str) -> &'static str {
    match folder {
        "bodies" => "Bodies",
        "sketches" => "Sketches",
        _ => "Construction",
    }
}

/// What an item's eye says while it is on but the folder or group `key` around it is hidden, so
/// the item still isn't drawn (#31170).
pub(crate) fn hidden_by_folder(app: &SolveApp, key: &str) -> String {
    let last = key.rsplit_once('/').map_or(key, |(_, last)| last);
    let group = last.strip_prefix('g').and_then(|id| id.parse::<u64>().ok()).and_then(|id| find_group(app, ObjectId::numbered(id)));
    let folder = group.map_or_else(|| solidcraft_ui_text::tr_label(folder_label(last)), |g| g.name.as_str());
    tr!("browser.hidden_by_folder", folder = folder)
}

fn folder_static(folder: &str) -> &'static str {
    match folder {
        "bodies" => "bodies",
        "sketches" => "sketches",
        _ => "construction",
    }
}

/// Whether a component's Bodies folder is folded away, its bodies (and groups) listed straight
/// under the component or placement row (Preferences › Interface › Bodies folders, #4217).
/// `scope` is that row's tree key (`c{id}`, `o:{path}`) and `bodies` how many items the folder
/// holds. The design's own folder always stays, and so does a hidden one: its eye is the way back.
/// Whether this folder is left out because "Hide the Sketches folder" or "Hide the Construction
/// folder" is on: the History lists those items. A search still lists the folder, so an item can be
/// found by name.
fn folder_hidden_by_preference(app: &SolveApp, folder: &str) -> bool {
    let hidden = match folder {
        "sketches" => app.preferences.browser_hide_sketches_folder,
        "construction" => app.preferences.browser_hide_construction_folder,
        _ => false,
    };
    hidden && !app.tree.search.on()
}

fn bodies_folded(app: &SolveApp, comp: u64, scope: &str, bodies: usize) -> bool {
    use crate::prefs::BodiesFolders;
    if comp == 0 || bodies == 0 || app.session.folder_hidden(&format!("{scope}/bodies")) {
        return false;
    }
    match app.preferences.browser_bodies_folders {
        BodiesFolders::Always => false,
        BodiesFolders::Several => bodies == 1 && !app.session.doc.browser_groups.iter().any(|g| g.component == comp && g.folder == "bodies"),
        BodiesFolders::Never => true,
    }
}

/// A component's folder: its row, its groups and its items. Rows are drag sources; items,
/// groups and the folder row are drop targets (reorder, into a group, out of groups).
#[allow(clippy::too_many_arguments)]
fn folder_rows_at(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    comp: u64,
    path: Option<&[u64]>,
    folder: &str,
    depth: usize,
    acts: &mut Actions,
    data: &cache::Folder,
) {
    if data.key.is_empty() {
        return;
    }
    // A search lists the folders that hold a match (`folder_level` lists the matches).
    let searching = app.tree.search.on();
    // A folder hidden by its own eye stays listed, so that eye can show its items again.
    if folder_hidden_by_preference(app, folder) && !app.session.folder_hidden(&data.key) {
        return;
    }
    if app.tree.search.hits().is_some_and(|h| !h.folder(path.unwrap_or(&[]), folder)) {
        return;
    }
    let fstatic = folder_static(folder);
    let key = &data.key;
    let prefix = key.rsplit_once('/').map_or(key.as_str(), |(prefix, _)| prefix);
    // A folded folder draws no row: its groups and items move up into its place, and their own
    // eyes, hover and drops do its jobs. It is always open, as nothing could open it again.
    let render = crate::render_workspace::active(app);
    let folded = !render && folder == "bodies" && bodies_folded(app, comp, prefix, data.count);
    let start_open = rows_start_open(app);
    // With the history in the browser the sketches are there too: their folder starts closed.
    let folder_start_open = start_open && !(folder == "sketches" && app.preferences.history_in_browser);
    let open = folded || is_open(app, key, folder_start_open);
    let inner = if folded { depth } else { depth + 1 };
    // The folder's eye is its own: hiding it hides its items without changing theirs, and its
    // items never change it. It and everything in it fade while it or a placement above is
    // hidden, whatever their own eyes say.
    let shown = !app.session.folder_hidden(key);
    let folder_faded = !shown || path.is_some_and(|p| !app.session.occurrence_visible(p));
    if !render {
        // Dropping on the folder row takes items out of their groups, to the end. Bodies or sketches
        // from another component's folder move into this component, as a drop on its row does
        // (#3270: the Bodies folder looked like the place to drop a body, and took nothing).
        let accept = |d: &Dragged, zone: Zone| {
            zone == Zone::Into
                && same_document(app, d)
                && item_drag(d).is_some_and(|d| d.folder == fstatic && (d.comp == comp || (d.folder != "construction" && d.groups.is_empty())))
        };
        let r = if folded {
            Hit::default()
        } else {
            node_row(
                rows,
                Spec { key, drops: panel::Drops { before: false, into: true, after: false }, accept: Some(&accept), ..Default::default() },
                Row {
                    depth,
                    fold: Some(open),
                    eye: Some(shown),
                    icon: "folder",
                    label: folder_label(folder),
                    dim: folder_faded || searching,
                    mark: if acts.lit.any() { acts.lit.branch(app, data.entries()) } else { Mark::None },
                    ..Default::default()
                },
            )
        };
        if r.fold {
            toggle(app, key, folder_start_open);
        } else if r.clicked {
            // The Bodies label is the whole set while a command is asking for bodies. The arrow
            // still folds it. With no such command, the label folds, as it always has.
            let names: Vec<String> = data.entries().flat_map(|e| e.bodies.clone()).collect();
            if !offer_bodies(app, &names, Take::Toggle) {
                pick_folder(app, key);
                toggle(app, key, folder_start_open);
            }
        }
        if r.eye {
            // Alt-click (Option on macOS) shows or hides every item in a Bodies (#29120) or
            // Sketches (#29117) folder, its groups included.
            let alt = rows.ui().input(|i| i.modifiers.alt);
            if alt && fstatic == "bodies" {
                toggle_bodies_folder(app, comp, prefix);
            } else if alt && fstatic == "sketches" {
                toggle_sketches_folder(app, comp, prefix);
            } else {
                toggle_folder(app, key);
            }
        }
        if r.hovered {
            acts.hover(data.entries().flat_map(|e| &e.bodies));
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::Folder { component: comp, folder: fstatic.to_string(), scope: prefix.to_owned() }));
        }
        if let Some((d, _, source)) = r.dropped_as::<ItemDrag>() {
            acts.drop_from(
                source,
                if d.comp == comp {
                    DropAction::Order {
                        comp,
                        folder: fstatic,
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                        order: order_before(&data.top_order, &d.entries(), None),
                    }
                } else {
                    DropAction::Component { to: comp, folder: d.folder, keys: d.keys.clone(), path: path.map(<[u64]>::to_vec) }
                },
            );
        }
        if !open {
            return;
        }
    }
    folder_level(app, rows, comp, path, fstatic, prefix, &data.rows, None, inner, &data.top_order, folder_faded, acts);
}

/// The rows of a folder's top level, or of one group (`holder`), at `depth`; groups draw their
/// own rows the same way one level deeper. `top` is the folder's top-level order as drawn.
#[allow(clippy::too_many_arguments)]
fn folder_level(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    comp: u64,
    path: Option<&[u64]>,
    fstatic: &'static str,
    prefix: &str,
    level: &[cache::Row],
    holder: Option<ObjectId>,
    depth: usize,
    top: &[BrowserEntry],
    faded: bool,
    acts: &mut Actions,
) {
    let render = crate::render_workspace::active(app);
    let start_open = rows_start_open(app);
    let searching = app.tree.search.on();
    let at = path.unwrap_or(&[]);
    // The render workspace has always listed a folder's loose items above its groups.
    let items_first = render && holder.is_none();
    let ordered = level
        .iter()
        .filter(|r| items_first && matches!(r, cache::Row::Item(_)))
        .chain(level.iter().filter(|r| !items_first || matches!(r, cache::Row::Group(_))));
    for row in ordered {
        let group = match row {
            cache::Row::Item(e) => {
                if app.tree.search.hits().is_none_or(|h| h.row(at, fstatic, &e.key)) {
                    entry_row(app, rows, comp, path, fstatic, e, depth, holder, top, faded, acts);
                }
                continue;
            }
            cache::Row::Group(g) => g,
        };
        let (id, gkey) = (group.id, &group.key);
        let group_matches = app.tree.search.hits().is_some_and(|h| h.group(at, fstatic, id));
        let has_match_inside = app
            .tree
            .search
            .hits()
            .is_none_or(|h| group.any_entry(&|e| h.row(at, fstatic, &e.key)) || group.any_group(&|gid| h.group(at, fstatic, gid)));
        if searching && !group_matches && !has_match_inside {
            continue;
        }
        let gopen = is_open(app, gkey, start_open);
        let gshown = !app.session.folder_hidden(gkey);
        let group_faded = faded || !gshown;
        let label = group.label.as_str();
        let emphasis = app.tree.search.hits().filter(|_| group_matches).and_then(|h| h.span(label));
        // Keep the group's exact name in the label and show its item count in the muted
        // trailing count column, so a two-item group does not look like a duplicate "(2)" rename (#25301).
        let count = if render {
            if !gopen { tr!("render.tree_more", count = &group.count.to_string()) } else { String::new() }
        } else {
            group.count.to_string()
        };
        // The top of the row puts the drop before the group; the rest puts it inside.
        let level_of = app.session.doc.group_level(id);
        let fits = |d: &ItemDrag, parent_level: usize| {
            let doc = &app.session.doc;
            d.groups.iter().all(|g| !doc.group_within(id, *g) && parent_level + doc.group_height(*g) <= solidcraft_engine::doc::MAX_GROUP_NESTING)
        };
        let accept = |d: &Dragged, zone: Zone| {
            same_document(app, d)
                && item_drag(d)
                    .is_some_and(|d| d.comp == comp && d.folder == fstatic && fits(d, if zone == Zone::Before { level_of - 1 } else { level_of }))
        };
        let r = node_row(
            rows,
            // Groups don't drag during a search: it shows only part of a folder, and a new order needs every item.
            Spec {
                key: gkey,
                drag: (!searching).then_some(DRAG_ITEMS),
                drops: panel::Drops { before: true, into: true, after: false },
                accept: Some(&accept),
                ..Default::default()
            },
            Row {
                depth,
                fold: (!searching || has_match_inside).then_some(gopen),
                eye: (!render || gopen).then_some(gshown),
                icon: if render { "" } else { "folder" },
                label,
                name: true,
                rename: true,
                dim: group_faded || (render && !gopen) || (searching && !group_matches),
                count: &count,
                emphasis,
                mark: if acts.lit.any() { acts.lit.branch(app, group.entries()) } else { Mark::None },
                ..Default::default()
            },
        );
        // Stable handle for automation when a group and one of its items share a name.
        if let Some(rect) = r.rect {
            crate::scenario::publish_handle(&format!("row:group:{id}"), rect.center());
        }
        // Dragging a group row moves the group; a press on its arrow or eye is not a drag.
        if r.drag_started {
            rows.drag_with(vec![node_id(gkey)], Some(Payload::new(ItemDrag { comp, folder: fstatic, keys: Vec::new(), groups: vec![id] })));
        }
        // With a dialog open a second click picks again: the dialog takes the group's bodies.
        if r.slow_rename && app.dialog.is_none() {
            start_inline_rename(app, crate::context_menu::RenameWhat::Group(id), r.name_at());
        } else if r.fold {
            toggle(app, gkey, start_open);
        } else if r.clicked {
            let names: Vec<String> = group.entries().into_iter().flat_map(|e| e.bodies.clone()).collect();
            if !offer_bodies(app, &names, Take::Toggle) {
                pick_folder(app, gkey);
                toggle(app, gkey, start_open);
            }
        }
        inline_rename(app, rows.ui(), r.name_at(), &group.label);
        if r.eye {
            // Alt-click (Option on macOS) shows or hides everything in the group (#26012).
            // Ctrl-click stays Isolate, as on every other eye.
            if rows.ui().input(|i| i.modifiers.alt) {
                toggle_group_contents(app, id, prefix);
            } else {
                toggle_folder(app, gkey);
            }
        }
        if r.hovered {
            acts.hover(group.entries().into_iter().flat_map(|e| &e.bodies));
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::Group { id, scope: prefix.to_owned() }));
        }
        if let Some((d, zone, source)) = r.dropped_as::<ItemDrag>() {
            let before = BrowserEntry::Group(id);
            acts.drop_from(
                source,
                match (zone, holder) {
                    (Zone::Into, _) => {
                        DropAction::Move { comp, folder: fstatic, keys: d.keys.clone(), groups: d.groups.clone(), group: Some(id), before: None }
                    }
                    (Zone::Before | Zone::After, Some(h)) => DropAction::Move {
                        comp,
                        folder: fstatic,
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                        group: Some(h),
                        before: Some(before),
                    },
                    (Zone::Before | Zone::After, None) => DropAction::Order {
                        comp,
                        folder: fstatic,
                        order: order_before(top, &d.entries(), Some(&before)),
                        keys: d.keys.clone(),
                        groups: d.groups.clone(),
                    },
                },
            );
        }
        if gopen && (!searching || has_match_inside) {
            folder_level(app, rows, comp, path, fstatic, prefix, &group.rows, Some(id), depth + 1, top, group_faded, acts);
        }
    }
}

/// `top` with the dragged entries moved to just before `before` (to the end without it).
fn order_before(top: &[BrowserEntry], dragged: &[BrowserEntry], before: Option<&BrowserEntry>) -> Vec<BrowserEntry> {
    let mut order: Vec<BrowserEntry> = top.iter().filter(|e| !dragged.contains(e)).cloned().collect();
    let at = before.and_then(|b| order.iter().position(|e| e == b)).unwrap_or(order.len());
    for (i, e) in dragged.iter().enumerate() {
        order.insert(at + i, e.clone());
    }
    order
}

pub(crate) fn start_inline_rename(app: &mut SolveApp, what: crate::context_menu::RenameWhat, row: NameAt) {
    if let Some(row_id) = row.row_id {
        crate::row_rename::start(app, what, row_id, row.rect.map(|rect| rect.left_bottom()).unwrap_or_default());
    }
}

/// Edit a browser name in its row ([`crate::row_rename::editor`]).
pub(crate) fn inline_rename(app: &mut SolveApp, ui: &mut egui::Ui, row: NameAt, label: &str) {
    if let (Some(edit_rect), Some(row_id)) = (row.label_rect, row.row_id) {
        crate::row_rename::editor(app, ui, row_id, edit_rect, &format!("rename:{label}"));
    }
}

/// One item row of a folder.
#[allow(clippy::too_many_arguments)]
fn entry_row(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    comp: u64,
    path: Option<&[u64]>,
    folder: &'static str,
    e: &Entry,
    depth: usize,
    group: Option<ObjectId>,
    top: &[BrowserEntry],
    // A placement or folder above is hidden: the row fades, its eye stays its own.
    parent_hidden: bool,
    acts: &mut Actions,
) {
    let appearance = crate::render_workspace::scene::decoration(app, &e.bodies);
    if crate::render_workspace::active(app) && !crate::render_workspace::scene::matches_query(app, &e.label, &appearance.name) {
        return;
    }
    app.tree.remember(&e.row_key);
    // A search lists what it found and what holds it. The rows a row folds open on that aren't
    // searched (a sketch's patterns, a body's features) show neither them nor their fold until the
    // search ends.
    let unsearched = !app.tree.search.on();
    let pattern_key = e.patterns.as_deref().filter(|_| unsearched);
    let start_open = rows_start_open(app);
    let patterns_open = pattern_key.is_some_and(|key| is_open(app, key, start_open));
    let revealed = (folder == "bodies" && body_reveal(app).is_some_and(|b| e.row_key.strip_prefix("b:") == Some(b)))
        || (folder == "construction" && construction_reveal(app).is_some_and(|id| e.key == id.to_string()));
    // Features under bodies (#11945): the body row folds open on the features that built it.
    let built_key = (folder == "bodies"
        && unsearched
        && app.preferences.browser_body_features
        && !crate::render_workspace::active(app)
        && matches!(e.sel, Some(Sel::Body { .. })))
    .then(|| format!("{}/features", e.row_key));
    let built_open = built_key.as_deref().is_some_and(|key| is_open(app, key, false));
    if !rows.next_visible() && !patterns_open && !revealed && !built_open {
        rows.skip(node_id(&e.row_key), depth, Selectable::Yes(0));
        return;
    }
    let built: Vec<u64> = match &built_key {
        Some(_) => {
            prepare_model(app);
            app.tree.model.as_mut().map(|model| model.body_features(&app.session, &e.key)).unwrap_or_default()
        }
        None => Vec::new(),
    };
    let built_key = built_key.filter(|_| !built.is_empty());
    let (selected, mark) = acts.lit.row(app, e);
    let visible = e.is_visible(app, path);
    // The open sketch is drawn even in a hidden folder.
    let drawn_open =
        folder == "sketches" && e.key.parse().is_ok_and(|id| solidcraft_engine::view::open_sketch_drawn_at(&app.session, id, path.unwrap_or(&[])));
    let eye_note = (visible && parent_hidden && !drawn_open && (comp == 0 || path.is_some()))
        .then(|| app.session.item_hiding_folder(&solidcraft_engine::Session::folder_scope(path.unwrap_or(&[])), comp, folder, &e.key))
        .flatten()
        .map(|key| hidden_by_folder(app, &key));
    let locked = match &e.sel {
        Some(Sel::Body { name }) => app.session.visibility.locked_bodies.contains(name),
        _ => e.locked,
    };
    // What is cut (a body, a sketch, or a body made by a cut feature) has a dashed
    // outline until Paste moves it.
    let cut = (folder == "bodies" && crate::edit_clipboard::body_is_cut(app, &e.key))
        || matches!(&e.sel, Some(Sel::Feature { id }) if app.cut.features.contains(id));
    let badges: &[&str] = if locked { &["lock"] } else { &[] };
    // Cached with the evaluated model; the preference is read as the row is drawn.
    let sketch_state = e.sketch_state.filter(|_| app.preferences.sketch_state_icons);
    let state_tip = sketch_state.map(crate::sketch_state::SketchState::text);
    // A sketch's own colour (#18115) is read from the design as the row is drawn.
    let ink = match &e.sel {
        Some(Sel::Feature { id }) => crate::sketch_state::icon_ink(app, *id, sketch_state, &Tokens::get()),
        _ => sketch_state.and_then(|state| state.ink(&Tokens::get())),
    };
    // Items of this folder dropped on the row go before it (in its group, or the folder's order).
    let fits = |d: &ItemDrag| {
        let doc = &app.session.doc;
        let level = group.map_or(0, |g| doc.group_level(g));
        d.groups
            .iter()
            .all(|g| group.is_none_or(|h| !doc.group_within(h, *g)) && level + doc.group_height(*g) <= solidcraft_engine::doc::MAX_GROUP_NESTING)
    };
    let accept = |d: &Dragged, zone: Zone| {
        zone == Zone::Before
            && same_document(app, d)
            && item_drag(d).is_some_and(|d| d.comp == comp && d.folder == folder && !d.keys.contains(&e.key) && fits(d))
    };
    // With marks on (Preferences › Sketch), a sketch's name follows its state's mark: (-) or (+).
    // Scripts and the rename box keep the name alone.
    let marked = crate::sketch_state::SketchState::marked(e.sketch_state, app.preferences.sketch_state_marks, &e.label);
    let shift = marked.as_ref().map_or(0, |shown| shown.len().saturating_sub(e.label.len()));
    // A row listed in a search is a match: the matched part of its name is drawn strong.
    let emphasis = app.tree.search.hits().and_then(|h| h.span(&e.label)).map(|span| span.start + shift..span.end + shift);
    let r = node_row(
        rows,
        // Items don't drag during a search, as groups don't (`folder_level`).
        Spec {
            key: &e.row_key,
            item: true,
            class: class::MODEL,
            drag: unsearched.then_some(DRAG_ITEMS),
            drops: panel::Drops { before: true, into: false, after: false },
            accept: Some(&accept),
        },
        Row {
            depth,
            fold: pattern_key.map(|_| patterns_open).or(built_key.as_ref().map(|_| built_open)),
            eye: Some(visible),
            eye_note: eye_note.as_deref(),
            icon: e.icon,
            kind_tip: e.tip,
            label: marked.as_deref().unwrap_or(&e.label),
            handle: marked.is_some().then_some(e.label.as_str()),
            name: true,
            rename: true,
            selected,
            dim: !visible || parent_hidden,
            cut,
            color: e.color,
            swatch: appearance.swatch,
            secondary: &appearance.name,
            count: &appearance.count,
            icon_ink: ink,
            tip: state_tip.as_deref(),
            badges,
            mark,
            emphasis,
            status: e.defect.as_ref().and_then(|tip| tip.warning.as_ref()).map(|_| Status::Warning),
            status_tip: e.defect.as_ref(),
            ..Default::default()
        },
    );
    // Drag: the selected items of this folder when this one is selected (in closed groups too),
    // else just this one.
    if r.drag_started {
        let keys: Vec<String> = if selected { selected_keys(app, comp, folder) } else { vec![e.key.clone()] };
        rows.drag_with(vec![node_id(&e.row_key)], Some(Payload::new(ItemDrag { comp, folder, keys, groups: Vec::new() })));
    }
    // A part that needs repair, under the pointer: its refused face is ringed in the view.
    if r.hovered
        && folder == "bodies"
        && let Some(Sel::Body { name }) = &e.sel
        && let Some(face) = app.session.model.state().body(&e.key).and_then(|b| b.body.smlib_refused()).and_then(|r| r.face)
    {
        crate::refused_part::ring(app, name, face);
    }
    if r.fold
        && let Some(key) = pattern_key
    {
        toggle(app, key, start_open);
    } else if r.fold
        && let Some(key) = &built_key
    {
        toggle(app, key, false);
    }
    if folder == "bodies"
        && body_reveal(app).is_some_and(|b| e.row_key.strip_prefix("b:") == Some(b))
        && let Some(rect) = r.rect
        && crate::semantic_content::scroll_acknowledged(rows.ui(), rect)
    {
        app.tree.reveal = None;
    }
    if folder == "construction"
        && construction_reveal(app).is_some_and(|id| e.key == id.to_string())
        && let Some(rect) = r.rect
        && crate::semantic_content::scroll_acknowledged(rows.ui(), rect)
    {
        app.tree.reveal_construction = None;
    }
    if r.eye {
        // Ctrl-click (Command on macOS) isolates this body, sketch or construction item. The
        // engine's isolate command keeps it and hides the others of its kind in one undo step
        // (#17864). A sketch and a construction item go by their feature id, as in `set_visible`.
        let isolate = rows.ui().input(|i| i.modifiers.ctrl || i.modifiers.command);
        let kept = match folder {
            "bodies" => json!(e.bodies),
            _ => e.key.parse::<u64>().map_or_else(|_| json!([]), |id| json!([id])),
        };
        if isolate && kept.as_array().is_some_and(|kept| !kept.is_empty()) {
            let _ = app.run("browser.visibility", json!({"items": kept, "visible": true, "isolate": true}));
        } else {
            set_visible(app, folder, &[e], !visible);
        }
    }
    if r.double
        && folder == "sketches"
        && let Ok(id) = e.key.parse()
    {
        app.edit_sketch_in(id, path.map(|path| (comp, path)));
    }
    // A click a dialog takes as a pick (below) leaves the selection as it was: nothing to rename.
    // With no dialog open, a construction row is selected like any other and renames.
    let shift = rows.ui().input(|i| i.modifiers.shift);
    let mut dialog_pick = r.clicked && app.dialog.is_some() && (folder == "construction" || (folder == "bodies" && !shift));
    if r.clicked && !(r.double && folder == "sketches") {
        // A body row with a dialog open is a pick, as Combine does (#4452), unless Shift is
        // asking for the rows between this one and the anchor.
        if folder == "construction" || (folder == "bodies" && !shift && app.dialog.is_some()) {
            if let Some(s) = e.sel.clone() {
                pick_from_browser(app, s, r.how.as_ref());
            }
        } else if folder == "sketches"
            && !rows.ui().input(|i| i.modifiers.any())
            && let Some(Sel::Feature { id }) = e.sel
            && pick_sketch_into_dialog(app, id)
        {
            // The open form took the sketch.
            dialog_pick = true;
        } else if click_select(app, r.how.as_ref(), e.sel.clone()) {
            release_dialog_value_focus(app, rows.ui().ctx());
        }
        // A double-click on a construction plane, axis or point opens its editor, as its row in
        // the Features folder does (#30163): an open sketch or tool ends first, and inside a
        // placement its component is active while it is edited (#12720).
        let edit = (r.double && !dialog_pick && folder == "construction").then(|| e.key.parse::<u64>().ok()).flatten();
        if let Some(id) = edit {
            app.edit_feature_in(id, path.map(|path| (comp, path)));
        }
        // A double-click or a slower second click renames the row (sketch and construction
        // double-clicks edit instead), like F2.
        // Only a rename this click started is edited in the row: a refused one still open belongs
        // to its own row.
        if ((r.double && edit.is_none()) || r.slow_rename)
            && !dialog_pick
            && crate::context_menu::rename_selection(app, r.rect.map(|x| x.left_bottom()).unwrap_or_default())
            && let Some(rename) = app.menu.rename.as_mut()
            && let Some(row_id) = r.row_id
        {
            rename.inline = true;
            rename.inline_id = Some(row_id);
        }
    }
    inline_rename(app, rows.ui(), r.name_at(), &e.label);
    if r.hovered && !e.bodies.is_empty() {
        acts.hover(e.bodies.iter());
    }
    if r.hovered
        && let Thing::Plane(name) = &e.thing
    {
        acts.hover_plane = Some(name.clone());
        // Its feature too, as an axis or point row names its own: the view draws a hidden plane
        // for this row only, not for another of the same name (#30340).
        if let Ok(id) = e.key.parse() {
            acts.hover_feature = Some(id);
        }
    }
    if r.hovered
        && let Thing::Sketch(id) = &e.thing
    {
        acts.hover_feature = Some(*id);
        acts.hovered = true;
    }
    if r.hovered
        && matches!(&e.thing, Thing::Axis(_) | Thing::Point(_))
        && let Ok(id) = e.key.parse()
    {
        acts.hover_feature = Some(id);
        acts.hovered = true;
    }
    if r.hovered
        && let Thing::Feature(id) = &e.thing
    {
        acts.hover_feature = Some(*id);
        acts.hovered = true;
    }
    if let Some(p) = r.secondary
        && let Some(t) = e.target.clone()
    {
        if !selected && let Some(s) = &e.sel {
            let_go_of_picks(app);
            app.tree.picked_components.clear();
            let _ = app.run("select.set", json!({ "items": [s] }));
        }
        acts.menu = Some((p, t));
    }
    if patterns_open && let Some(Sel::Feature { id }) = &e.sel {
        let dim = !visible || parent_hidden;
        crate::sketch_pattern_tree::browser_rows(app, rows, *id, depth + 1, path.map(|path| (comp, path)), dim);
        crate::sketch_link_tree::browser_rows(app, rows, *id, depth + 1, path.map(|path| (comp, path)), dim);
        crate::sketch_group_tree::browser_rows(app, rows, *id, depth + 1, path.map(|path| (comp, path)), dim);
    }
    if built_open && built_key.is_some() {
        features::body_rows(app, rows, acts, comp, path.unwrap_or_default(), &e.row_key, &built, depth + 1);
    }
    if let Some((d, _, source)) = r.dropped_as::<ItemDrag>() {
        let before = BrowserEntry::item(&e.key);
        acts.drop_from(
            source,
            match group {
                Some(g) => DropAction::Move { comp, folder, keys: d.keys.clone(), groups: d.groups.clone(), group: Some(g), before: Some(before) },
                None => DropAction::Order {
                    comp,
                    folder,
                    order: order_before(top, &d.entries(), Some(&before)),
                    keys: d.keys.clone(),
                    groups: d.groups.clone(),
                },
            },
        );
    }
}

/// Keys of the selected items of a component folder.
fn selected_keys(app: &SolveApp, comp: u64, folder: &str) -> Vec<String> {
    entries(app, comp, folder).into_iter().filter(|e| e.selected).map(|e| e.key).collect()
}

/// At least one placement must change parent, and every move must have an unambiguous source and be cycle-free.
fn occurrence_can_land(app: &SolveApp, d: &PlacementDrag, parent: u64) -> bool {
    let doc = &app.session.doc;
    let mut moving = false;
    let mut seen = std::collections::BTreeSet::new();
    for path in &d.paths {
        let Some(&id) = path.last() else { return false };
        let Some(o) = doc.occurrences.iter().find(|o| o.id == id) else { return false };
        if o.parent == parent {
            continue;
        }
        // A shared child seen through two instances has only one editable placement transform.
        if !seen.insert(id) || (parent != 0 && doc.inside_component(parent, o.component)) {
            return false;
        }
        moving = true;
    }
    moving
}

/// When every dragged placement is a direct child of `parent`, return their occurrence ids.
fn placements_of_parent(app: &SolveApp, d: &PlacementDrag, parent: u64) -> Option<Vec<u64>> {
    let occurrences = &app.session.doc.occurrences;
    let mut ids = Vec::with_capacity(d.paths.len());
    for path in &d.paths {
        let id = path.last().copied()?;
        occurrences.iter().find(|o| o.id == id && o.parent == parent)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    (!ids.is_empty()).then_some(ids)
}

/// When every dragged placement is already a direct child of `parent` and at least one sits in a
/// `"components"` browser group, return their occurrence ids so dropping onto `parent` takes them
/// out to the top level.
fn grouped_children_of(app: &SolveApp, d: &PlacementDrag, parent: u64) -> Option<Vec<u64>> {
    let ids = placements_of_parent(app, d, parent)?;
    let any_grouped = ids.iter().any(|id| app.session.doc.group_of_item(parent, "components", &id.to_string()).is_some());
    any_grouped.then_some(ids)
}

/// Placement keys in `ids`, ordered as they appear in `parent`'s `"components"` tree (top level
/// and groups in displayed order, with any remaining ids appended in their given order).
fn displayed_placement_keys(doc: &solidcraft_engine::doc::Document, parent: u64, ids: &[u64], top: &[BrowserEntry]) -> Vec<String> {
    fn walk_group(
        doc: &solidcraft_engine::doc::Document,
        parent: u64,
        group: ObjectId,
        left: usize,
        wanted: &std::collections::HashSet<String>,
        out: &mut Vec<String>,
    ) {
        for e in doc.ordered_entries(parent, "components", Some(group)) {
            match e {
                BrowserEntry::Item(k) if wanted.contains(&k) && !out.contains(&k) => out.push(k),
                BrowserEntry::Group(c) if left > 0 => walk_group(doc, parent, c, left - 1, wanted, out),
                _ => {}
            }
        }
    }
    let keys: Vec<String> = ids.iter().map(u64::to_string).collect();
    let wanted: std::collections::HashSet<String> = keys.iter().cloned().collect();
    let mut out = Vec::with_capacity(keys.len());
    for e in top {
        match e {
            BrowserEntry::Item(k) if wanted.contains(k) && !out.contains(k) => out.push(k.clone()),
            BrowserEntry::Group(g) => walk_group(doc, parent, *g, solidcraft_engine::doc::MAX_GROUP_NESTING, &wanted, &mut out),
            _ => {}
        }
    }
    for k in keys {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// For placements dropped before a sibling, their shared parent and occurrence ids to reorder.
fn occurrence_sibling(app: &SolveApp, d: &PlacementDrag, target: u64) -> Option<(u64, Vec<u64>)> {
    let occurrences = &app.session.doc.occurrences;
    let parent = occurrences.iter().find(|o| o.id == target)?.parent;
    let mut dragged = Vec::with_capacity(d.paths.len());
    for path in &d.paths {
        let id = path.last().copied().filter(|id| *id != target && !dragged.contains(id))?;
        occurrences.iter().find(|o| o.id == id && o.parent == parent)?;
        dragged.push(id);
    }
    (!dragged.is_empty()).then_some((parent, dragged))
}

/// A drop, applied after the tree is drawn.
enum DropAction {
    /// Into a group (before an item of it), or out of groups.
    Move { comp: u64, folder: &'static str, keys: Vec<String>, groups: Vec<ObjectId>, group: Option<ObjectId>, before: Option<BrowserEntry> },
    /// Out of groups, in this order of the folder's top level.
    Order { comp: u64, folder: &'static str, keys: Vec<String>, groups: Vec<ObjectId>, order: Vec<BrowserEntry> },
    /// Into another component (bodies and sketches), dropped on the row of the placement `path`:
    /// that placement places the bodies, which a component placed more than once needs.
    Component { to: u64, folder: &'static str, keys: Vec<String>, path: Option<Vec<u64>> },
    /// Placements moved into another component (or the design, `parent` 0) as one edit.
    Reparent { paths: Vec<Vec<u64>>, parent: u64, parent_path: Vec<u64> },
    /// A drawing's sheets, every one's id in the new order.
    SheetOrder { order: Vec<u64> },
}

fn entry_json(e: &BrowserEntry) -> Value {
    match e {
        BrowserEntry::Group(id) => json!(id),
        BrowserEntry::Item(k) => json!(k),
    }
}

/// Items (strings) and groups (numbers), as the browser commands take them.
fn entries_json(keys: &[String], groups: &[ObjectId]) -> Vec<Value> {
    keys.iter().map(|k| json!(k)).chain(groups.iter().map(|g| json!(g))).collect()
}

fn apply_drop(app: &mut SolveApp, d: DropAction) {
    match d {
        DropAction::Move { comp, folder, keys, groups, group, before } => {
            let items = entries_json(&keys, &groups);
            let before = before.map(|b| entry_json(&b));
            let _ = app.run("browser.move", json!({ "component": comp, "folder": folder, "items": items, "group": group, "before": before }));
        }
        DropAction::Order { comp, folder, keys, groups, order } => {
            let needs_move = keys.iter().any(|k| app.session.doc.group_of_item(comp, folder, k).is_some())
                || groups.iter().any(|g| app.session.doc.browser_group(*g).is_some_and(|g| g.parent.is_some()));
            if needs_move {
                let _ = app.run("browser.move", json!({ "component": comp, "folder": folder, "items": entries_json(&keys, &groups) }));
            }
            let order: Vec<Value> = order.iter().map(entry_json).collect();
            let _ = app.run("browser.order", json!({ "component": comp, "folder": folder, "order": order }));
        }
        DropAction::Component { to, folder, keys, path } => {
            let _ = match folder {
                "bodies" => {
                    let mut params = json!({ "bodies": keys, "component": to });
                    if let Some(path) = path {
                        params["component_path"] = json!(path);
                    }
                    app.run("component.move_bodies", params)
                }
                "sketches" => {
                    // Ids, as numbers: a string is a sketch's name first, and a sketch may be named like another one's id.
                    let ids: Vec<u64> = keys.iter().filter_map(|k| k.parse().ok()).collect();
                    app.run("component.move_sketches", json!({ "sketches": ids, "component": to }))
                }
                _ => Ok(serde_json::Value::Null),
            };
        }
        DropAction::Reparent { paths, parent, parent_path } => {
            let params = json!({ "occurrences": paths, "component": parent, "component_path": parent_path });
            match app.run("browser.reparent", params) {
                Ok(out) => {
                    for id in out["occurrences"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                        let to: Vec<u64> = parent_path.iter().copied().chain([id]).collect();
                        close_placement(app, &to);
                    }
                }
                Err(e) => app.set_status(e, true),
            }
        }
        DropAction::SheetOrder { order } => crate::drawing_workspace::reorder_sheets(app, &order),
    }
}

// ---------------------------------------------------------------------------------------------
// Panels opened from the menus
// ---------------------------------------------------------------------------------------------

/// Dimensions of finished sketches whose dimensions are shown (Show Dimensions), drawn with the
/// viewport's own `painter` like the sketch being edited draws its own (`crate::dim_view`), so
/// panels and the ribbon over the viewport cover them (#16846). A double-click on a value edits
/// it in place without editing the sketch (`crate::dim_view::model_double_click`).
pub fn dims_overlay(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let window = painter.ctx().viewport_id();
    crate::dim_view::set_model_drawn_in(window, app.viewport.tile, Vec::new());
    let shown = &app.session.visibility.shown_dimensions;
    // Edit Dimensions' sketch is usually one a feature used up, so hidden: its dimensions show anyway.
    let edit = app.viewport.edit_dimensions;
    let annotations = !app.session.doc.annotations.planes.is_empty();
    if shown.is_empty() && edit.is_none() && !annotations {
        return;
    }
    // Show Dimension draws the dimensions of a sketch an Extrude used up, and so hid: that is when
    // they are asked for. A sketch the user hid with its eye, a hidden part or a hidden Sketches
    // folder takes them away.
    let placed = |id: &u64| {
        !app.session.sketch_hidden(*id, None) && app.session.feature_placement_visible(*id) && !app.session.feature_folder_hidden(*id, "sketches")
    };
    let mut ids: Vec<u64> = shown.iter().copied().filter(placed).collect();
    // A sketch both shown and under Edit Dimensions is drawn once.
    ids.extend(edit.filter(|id| !ids.contains(id)));
    let mut drawn = Vec::new();
    let st = crate::open_meshing::still_world(app);
    for id in ids.into_iter().filter(|id| app.session.active_sketch != Some(*id)) {
        let Some(ss) = st.sketch(id) else { continue };
        // A hidden sketch: its lines under its dimensions, faint. Not under a feature's own values
        // (Edit Dimensions on a feature or its face), unless the sketch's dimensions are shown too.
        let feature_values = Some(id) == edit && app.viewport.edit_feature.is_some() && !shown.contains(&id);
        if !feature_values && !sketch_visible(app, id) {
            sketch_shadow(app, painter, proj, &ss.sketch, &ss.plane);
        }
        sketch_dims(app, painter, proj, id, &ss.sketch, &ss.plane, &ss.report.failing, false, &mut drawn);
    }
    // A model annotation plane's dimensions (RFC 0025) are sketch dimensions: drawn the same way.
    if annotations {
        crate::model_annotations::draw_dims(app, painter, proj, &mut drawn);
    }
    crate::dim_view::set_model_drawn_in(window, app.viewport.tile, drawn);
}

/// A hidden sketch's lines (`sk`, on `plane`) under the dimensions Edit Dimensions shows for it
/// (#6642): its geometry in the dimension colour, faint like a shadow so the model stays in front,
/// and its construction, centre and projected lines fainter still, in the construction colour.
fn sketch_shadow(
    app: &SolveApp,
    painter: &egui::Painter,
    proj: &crate::viewport::Proj,
    sk: &solidcraft_engine::sketch::Sketch,
    plane: &cad_values::Plane,
) {
    let tk = Tokens::get();
    let normal = Stroke::new(1.5, crate::prefs::dimension_colour(&app.preferences, false).gamma_multiply(0.4));
    let reference = Stroke::new(1.0, tk.sketch_construction.gamma_multiply(0.3));
    for (index, curve) in sk.curves.iter().enumerate() {
        let points: Vec<egui::Pos2> = sk.polyline(index).into_iter().filter_map(|p| proj.to_screen(plane.to_world(p))).collect();
        if points.len() < 2 {
            continue;
        }
        let stroke = if curve.construction || curve.centerline || curve.link.is_some() { reference } else { normal };
        painter.add(egui::Shape::line(points, stroke));
    }
}

/// The dimensions of sketch `id` (`sk`, on `plane`), drawn over the model as a finished sketch's
/// shown dimensions are, each one's value box kept in `drawn` for clicks. A dimension with a
/// tolerance shows it after its value. An annotation plane's (`annotation`) are driven because they
/// measure the model, but they are the part's dimensions, so they read as normal ones: no
/// parentheses, the normal dimension colour. Their text lies along the plane, never upside down,
/// and they fade as the view turns the plane edge-on (RFC 0025, §5.3); a drag moves their text.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sketch_dims(
    app: &SolveApp,
    painter: &egui::Painter,
    proj: &crate::viewport::Proj,
    id: u64,
    sk: &solidcraft_engine::sketch::Sketch,
    plane: &cad_values::Plane,
    failing: &[String],
    annotation: bool,
    drawn: &mut Vec<crate::dim_view::ModelDim>,
) {
    use cad_values::Vec2;
    use solidcraft_engine::sketch::{DimFrame, chain_centres, default_text, dim_layout_reaching, dim_reach};
    let rect = painter.clip_rect();
    let tk = Tokens::get();
    let to = |p: Vec2| proj.to_screen(plane.to_world(p));
    // Unplaced dimensions sit away from the middle of the sketch.
    let centres = chain_centres(sk);
    let n = centres.len().max(1) as f64;
    let middle = centres.iter().fold(Vec2::ZERO, |a, p| a + *p) * (1.0 / n);
    let hidden = crate::sketch_group_canvas::hidden_set(sk);
    let units = &app.session.doc.units;
    let unit_scale = solidcraft_engine::doc::display_units::unit_scale(units).0;
    let fade = if annotation { crate::model_annotations::edge_on_fade(proj, plane) } else { 1.0 };
    if fade <= 0.0 {
        return;
    }
    let doc = &app.session.doc;
    let asme = doc.annotations.standard_in_use(doc.sketch_component(id), units) == solidcraft_engine::geom::gdt::Standard::AsmeY14_5_2018;
    for c in sk.constraints.iter().filter(|c| !hidden.contains(c.id.as_str())) {
        let expr = c.param.as_ref().and_then(|p| app.session.doc.param(p)).map(|p| p.expr.as_str());
        let ratio = crate::dim_view::taper_ratio(doc, sk, &c.id, expr);
        let reversed = crate::dim_view::reversed_taper(&c.kind, ratio.as_deref());
        let expr = ratio.as_deref().or(expr);
        let shown = reversed.as_ref().unwrap_or(&c.kind);
        let Some(frame) = crate::dim_view::shown_frame(app.preferences.ellipse_axes, sk, shown, c.text) else { continue };
        let anchor = match frame {
            DimFrame::Linear { p0, p1, .. } => (p0 + p1) * 0.5,
            DimFrame::Radial { center, .. } | DimFrame::ArcLength { center, .. } | DimFrame::HalfAxis { center, .. } => center,
            DimFrame::Angular { vertex, .. } => vertex,
        };
        let Some(px) = crate::dim_view::mm_per_pixel(to, anchor) else { continue };
        // An auxiliary dimension reads in parentheses as a reference one does; an exact (basic) one
        // is boxed below.
        let reference = (c.driven && !annotation) || c.role == solidcraft_engine::sketch::DimensionRole::Auxiliary;
        let basic = c.role == solidcraft_engine::sketch::DimensionRole::Exact;
        let col = if annotation && crate::model_gdt::dimension_picked(app, id, &c.id) {
            tk.accent
        } else if failing.contains(&c.id) {
            crate::viewport::Conflict::glyph_colour(app, &tk)
        } else {
            crate::prefs::dimension_colour(&app.preferences, reference)
        }
        .gamma_multiply(fade);
        let angle = c.kind.is_angle();
        let tolerance = c.tolerance.as_ref().map(|t| t.suffix(|v| if angle { v.to_degrees() } else { v * unit_scale })).unwrap_or_default();
        let label =
            crate::dim_view::frame_label(&frame, &c.kind, expr, reference, units, app.preferences.length_decimals, app.preferences.angle_decimals);
        let galley = painter.layout_no_wrap(
            crate::dim_view::count_prefix(c.count, asme)
                + crate::dim_view::canvas_label(label, units, app.ui.dimension_hide_design_unit).as_str()
                + tolerance.as_str(),
            crate::dim_view::model_value_font(app),
            col,
        );
        let size = crate::dim_view::model_value_size(&galley);
        let half = Vec2::new(f64::from(size.x) * 0.5 * px, f64::from(size.y) * 0.5 * px);
        let lay = dim_layout_reaching(&frame, c.text.or_else(|| default_text(&frame, middle, px, half)), px, half, dim_reach(sk, shown));
        for line in &lay.lines {
            painter.add(egui::Shape::line(line.iter().filter_map(|q| to(*q)).collect(), Stroke::new(crate::dim_view::MODEL_LINE_PX, col)));
        }
        if annotation {
            // A datum feature on this dimension puts its triangle on these.
            crate::model_annotations::keep_dimension_lines(rect, id, &c.id, lay.lines.get(lay.extensions..).unwrap_or_default(), to);
        }
        for (tip, dir) in &lay.arrows {
            if let (Some(t), Some(back)) = (to(*tip), to(*tip - *dir * px)) {
                crate::icons::markers::dimension_arrow(painter, t, back, col);
            }
        }
        let Some(tc) = to(lay.text) else { continue };
        let back = tk.viewport_top.gamma_multiply(crate::dim_view::MODEL_VALUE_BACK * fade);
        let angle = if annotation { along_plane(to, lay.text, px) } else { 0.0 };
        let r = if angle == 0.0 {
            let r = Rect::from_center_size(tc, size);
            crate::dim_view::paint_model_value(painter, r, galley, col, fade);
            if basic {
                painter.rect_stroke(r, 0, Stroke::new(1.0, col), egui::StrokeKind::Inside);
            }
            r
        } else {
            let turn = egui::emath::Rot2::from_angle(angle);
            let h = size * 0.5;
            let corners: Vec<Pos2> =
                [vec2(-h.x, -h.y), vec2(h.x, -h.y), vec2(h.x, h.y), vec2(-h.x, h.y)].into_iter().map(|v| tc + turn * v).collect();
            let r = Rect::from_points(&corners);
            painter.add(egui::Shape::convex_polygon(corners, back, if basic { Stroke::new(1.0, col) } else { Stroke::NONE }));
            let mut text = egui::epaint::TextShape::new(tc + turn * vec2(3.0 - h.x, 1.0 - h.y), galley, col);
            text.angle = angle;
            painter.add(text);
            r
        };
        if rect.contains(tc) {
            let driven = c.driven.then(|| c.driven_param.clone()).flatten();
            let on_plane = annotation.then(|| Box::new((*plane, lay.text)));
            drawn.push(crate::dim_view::ModelDim { sketch: id, id: c.id.clone(), param: c.param.clone(), driven, text: r, on_plane });
        }
    }
}

/// The turn on screen that lays text along a plane's x direction at `at` (a point of the plane, `px`
/// millimetres a pixel there), turned half round when that would read upside down. None (0) when
/// the plane's x runs into the screen.
fn along_plane(to: impl Fn(cad_values::Vec2) -> Option<Pos2>, at: cad_values::Vec2, px: f64) -> f32 {
    let (Some(a), Some(b)) = (to(at), to(at + cad_values::Vec2::new(px * 20.0, 0.0))) else { return 0.0 };
    let run = b - a;
    if run.length() < 4.0 {
        return 0.0;
    }
    let angle = run.angle();
    if angle > std::f32::consts::FRAC_PI_2 {
        angle - std::f32::consts::PI
    } else if angle < -std::f32::consts::FRAC_PI_2 {
        angle + std::f32::consts::PI
    } else {
        angle
    }
}

/// The Capture Position question stands for saving.
pub const SAVE: &str = "__save";

/// It stands for Save As (`__save_as:<extension>:<name>`), which needs the question as Save
/// does: a file can't hold a move not captured yet (#9736).
const SAVE_AS: &str = "__save_as:";

/// It stands for the browser build's Download design.
pub const DOWNLOAD: &str = "__download";

/// The question standing for Save As under `name` with `extension`.
pub fn save_as_question(name: &str, extension: &str) -> String {
    format!("{SAVE_AS}{extension}:{name}")
}

/// Does starting `what` (a command id or [`SAVE`]) need the Capture Position question first?
/// Yes while components were moved without capturing their positions, except for the commands
/// that capture, revert or keep moving, and the ones that join, ground or unjoin parts: putting
/// an assembly together moves parts, and asking at every joint only got in the way (#26617).
///
/// A command that only reads the design never asks (#31977); where a moved component sits makes
/// no difference to it. That is one its specification declares read-only (Measure, Inspect
/// Design), or an analysis or report: an `inspect.` command that adds no undo step (Zebra, Draft,
/// Interference; Section adds one and asks), Component Properties and Check Contact. Other
/// commands that add no undo step still ask: some end a mode that moved parts (Finish Assemble)
/// or write the shown model out (Save, the exports).
pub fn needs_capture(app: &SolveApp, what: &str) -> bool {
    app.session.has_uncaptured_positions() && changes_or_writes(what) && app.tree.capture_prompt.is_none()
}

/// [`needs_capture`] with a dragged part's release still computing applied first: the design does
/// not have its move yet, and a file saved without the question would not hold it.
pub(crate) fn asks_capture(app: &mut SolveApp, what: &str) -> bool {
    if changes_or_writes(what) {
        crate::joint_drag::land(app);
    }
    needs_capture(app, what)
}

fn changes_or_writes(what: &str) -> bool {
    let reads = solidcraft_engine::find_command(what).is_some_and(|spec| {
        spec.effect == solidcraft_engine::plugin::Effect::Read
            || (!spec.undoable && (spec.id.starts_with("inspect.") || matches!(spec.id, "component.properties" | "contact.check")))
    });
    !reads
        && !matches!(
            what,
            "component.capture_position"
                | "component.revert_position"
                | "occurrence.move"
                | "occurrence.align"
                | "occurrence.drag"
                | "occurrence.ground"
                | "joint.create"
                | "joint.as_built"
                | "joint.edit"
                | "joint.limits"
                | "joint.rigid_group"
                | "joint.delete"
                | "joint.drive"
                | "joint.reach"
                | "joint.gear"
                | "joint.screw"
                | "joint.rack_pinion"
                | "motion.study"
                | "edit.undo"
                | "edit.redo"
        )
}

/// Answer the Capture Position question: `capture`, `revert` or `cancel`. The waiting command
/// (or save) then goes ahead, unless cancelled.
pub fn answer_capture(app: &mut SolveApp, action: &str) -> Result<(), String> {
    let Some(what) = app.tree.capture_prompt.clone() else { return Err("no Capture Position question is open".into()) };
    match action {
        "capture" => {
            // With a timeline entry or without one, as last chosen in Move/Copy (#42112).
            let (command, params) = crate::dialogs_move::capture_command(app.preferences.capture_in_timeline);
            let left = app.run(&command, params).ok().and_then(|out| out.get("pending").and_then(Value::as_u64));
            // A move that follows a parameter needs an entry to hold it, or the question would come back for ever.
            if left.is_some_and(|left| left > 0) {
                let (command, params) = crate::dialogs_move::capture_command(true);
                drop(app.run(&command, params));
            }
        }
        "revert" => drop(app.run("component.revert_position", json!({}))),
        "cancel" => {
            app.tree.capture_prompt = None;
            // A tab waiting to close after the save stays open (#9736).
            crate::documents::saved_for_close(app);
            return Ok(());
        }
        other => return Err(format!("unknown answer `{other}` (capture, revert, cancel)")),
    }
    app.tree.capture_prompt = None;
    if what == SAVE {
        crate::toolbar::save(app);
    } else if let Some((extension, name)) = what.strip_prefix(SAVE_AS).and_then(|rest| rest.split_once(':')) {
        crate::toolbar::save_as_named(app, name, extension);
    } else if what == DOWNLOAD {
        crate::toolbar::download_design(app);
    } else if !crate::weld_wait::refuses(app) {
        // (where the capture waits for a weld's bead the command would only ask again)
        app.start(&what);
    }
    // A save that finished here (no thread, or nothing to write) answers a tab waiting to close,
    // as the "save changes?" answer does; one under way answers when it ends.
    if app.saving.is_none() && !app.file_picker_busy() {
        crate::documents::saved_for_close(app);
    }
    Ok(())
}

/// The names the Bodies folder lists at the top level, for tests.
#[cfg(test)]
pub(crate) fn body_rows(app: &SolveApp) -> Vec<String> {
    entries(app, 0, "bodies").into_iter().map(|e| e.key).collect()
}

#[cfg(test)]
#[path = "section_browser_tests.rs"]
mod section_browser_tests;

#[cfg(test)]
#[path = "browser_card_tests.rs"]
mod card_tests;

#[cfg(test)]
#[path = "browser_placement_paint_tests.rs"]
mod placement_paint_tests;
