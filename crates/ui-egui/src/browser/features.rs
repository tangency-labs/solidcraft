//! Native feature rows in the component browser, separate from timeline layout and order.

use super::*;
use crate::history_rows::{HistoryFeature, HistoryRows};
use crate::semantic_content::FeatureDrag;
use solidcraft_engine::doc::TimelineGroup;
use solidcraft_engine::doc::ids::ObjectId;

#[derive(Clone, Debug)]
pub(crate) struct Reveal {
    pub id: u64,
    pub path: Vec<u64>,
    /// Native Features and combined History are distinct presentations of the same feature.
    history: bool,
}

#[cfg(test)]
thread_local! {
    /// Folded Features folders whose mark was worked out (the tests count them).
    static MARKS_WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Feature rows built, on screen or next to it (the tests count them).
    static ROWS_WORKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// History markers drawn (the tests count them).
    static MARKERS_DRAWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Faint markers drawn in inactive components' History (the tests count them).
    static FAINT_MARKERS_DRAWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Open the Features folder that lists this feature and scroll to its row, without changing the
/// active component or history marker. The folder is the one of the placement `body` belongs to:
/// without a body there is no telling which copy of a component was meant.
pub(crate) fn reveal(app: &mut SolveApp, id: u64, body: &str) {
    sync_reveals(app);
    let Some(feature) = app.session.doc.feature(id) else { return };
    if matches!(feature.kind, FeatureKind::Sketch { .. }) {
        return; // Sketches are listed in Sketches, not Features.
    }
    // With "Hide the Features folder" on there is no row to reach here: Find goes to the History
    // panel instead. (With the History in the Browser, Find uses `reveal_in_history`.)
    if app.preferences.browser_hide_features_folder && !app.preferences.history_in_browser {
        app.tree.reveal_feature = None;
        app.ui.show_timeline = true;
        crate::timeline_left::reveal_feature(app, id);
        super::request_timeline_reveal(app, id);
        reveal_shared_panel(app, "history");
        return;
    }
    let component = feature.component;
    let Some(source) = crate::open_meshing::session_world(&app.session).body(body).map(|selected| selected.definition_name().to_string()) else {
        return;
    };
    let Some(path) = super::placement_named(app, &source, component, body) else { return };
    app.ui.show_browser = true;
    reveal_shared_panel(app, "browser");
    app.tree.reveal = None;
    app.tree.reveal_occurrence = None;
    app.tree.reveal_construction = None;
    super::open_path(app, &path);
    let scope = if path.is_empty() { format!("c{component}") } else { occurrence_key(&path) };
    app.tree.open_row(&scope);
    app.tree.expanded.insert(format!("{scope}/features"));
    for folder in folder_chain(&app.session.doc.timeline_groups, id) {
        crate::timeline_folders::set_open(app, folder, true);
    }
    app.tree.reveal_feature = Some(Reveal { id, path, history: false });
}

/// With the history in the browser: open the feature's component and history, and scroll to it.
pub(crate) fn reveal_in_history(app: &mut SolveApp, id: u64) {
    sync_reveals(app);
    let Some(component) = app.session.doc.feature(id).map(|feature| feature.component) else { return };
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
    // Opened whichever way each row starts (Preferences › Layout can start rows closed).
    let start_open = rows_start_open(app);
    set_open(app, "c0", true, true);
    for depth in 1..=path.len() {
        set_open(app, &occurrence_key(&path[..depth]), start_open, true);
    }
    let scope = if path.is_empty() { format!("c{component}") } else { occurrence_key(&path) };
    set_open(app, &scope, path.is_empty() || start_open, true);
    set_open(app, &format!("{scope}/history"), true, true);
    app.tree.reveal_occurrence = None;
    app.tree.reveal_construction = None;
    for folder in folder_chain(&app.session.doc.timeline_groups, id) {
        crate::timeline_folders::set_open(app, folder, true);
    }
    app.tree.reveal_feature = Some(Reveal { id, path, history: true });
}

/// Feature folders hide later rows only while editing; history always lists every feature.
fn shown_features(app: &SolveApp, compact: bool) -> usize {
    let n = app.session.doc.features.len();
    if !compact && app.dialog.as_ref().is_some_and(|d| d.editing.is_some()) { app.session.doc.marker.unwrap_or(n) } else { n }
}

pub(super) fn rows(app: &mut SolveApp, rows: &mut Rows<'_>, component: u64, path: &[u64], depth: usize, acts: &mut Actions) {
    // Keep search results flat inside their own Features folder, even when the
    // normal browser shows the combined History. The history marker and its
    // drag targets belong to the unfiltered history, not the result list.
    if app.tree.search.on() {
        search_rows(app, rows, component, path, depth, acts);
        return;
    }
    // Compact history: every feature of the component, sketches too, in history order with the
    // marker, in place of the timeline.
    let compact = app.preferences.history_in_browser;
    // "Hide the Features folder": the History panel lists the features. A search returned above, so
    // it still shows them.
    if !compact && app.preferences.browser_hide_features_folder {
        return;
    }
    let shown = shown_features(app, compact);
    let has_features = match current_model(app) {
        Some(model) if compact => !model.history_features(&app.session, component).is_empty(),
        Some(model) => model.features.get(&component).is_some_and(|features| features.iter().any(|&index| index < shown)),
        None => app
            .session
            .doc
            .features
            .iter()
            .take(shown)
            .any(|feature| feature.component == component && (compact || !matches!(feature.kind, FeatureKind::Sketch { .. }))),
    };
    if !has_features {
        return;
    }
    let scope = if path.is_empty() { format!("c{component}") } else { occurrence_key(path) };
    // The history opens by default; the Features folder stays closed until opened.
    let (key, label) = if compact { (format!("{scope}/history"), tr!("ui.history_title")) } else { (format!("{scope}/features"), "Features") };
    // "History without a folder": the features are listed straight under the component, where the
    // folder's row would be, with no folder row to fold them.
    let flat = compact && app.preferences.browser_history_without_folder;
    let open = flat || is_open(app, &key, compact);
    // Folded, it carries the worst mark of what it holds. A row scrolled out of view paints
    // nothing, so its mark is not worked out: in a long tree of placements of a part with a long
    // history, every folder's mark scanned the design's whole history on every frame (#6083).
    // With the model, only the folder's own features are read (#14850).
    let (status, tip) = if open || !rows.next_visible() {
        (None, None)
    } else {
        #[cfg(test)]
        MARKS_WORKED_OUT.with(|n| n.set(n.get() + 1));
        match current_model(app) {
            Some(model) => {
                let worst = model.folder_status(app, component, compact);
                (worst.map(|(status, _)| status), worst.and_then(|(_, id)| crate::timeline::feature_tip(app, id)))
            }
            None => {
                let ids: Vec<u64> = app
                    .session
                    .doc
                    .features
                    .iter()
                    .filter(|f| f.component == component && (compact || !matches!(f.kind, FeatureKind::Sketch { .. })))
                    .map(|f| f.id)
                    .collect();
                crate::timeline::worst_status(app, &ids)
            }
        }
    };
    let [hover_or_picked, picked] = acts.lit.features_from_view(app);
    let mut lit_features: BTreeSet<u64> = [hover_or_picked, picked].into_iter().flatten().collect();
    if compact {
        lit_features.extend(lit_by_selection(app));
    }
    for thing in acts.lit.selected.iter().chain(&acts.lit.hovered) {
        match thing {
            Thing::Feature(id) | Thing::Sketch(id) => {
                lit_features.insert(*id);
            }
            _ => {}
        }
    }
    let mark = if !flat
        && acts.lit.any()
        && app
            .session
            .doc
            .features
            .iter()
            .take(shown)
            .any(|f| f.component == component && (compact || !matches!(f.kind, FeatureKind::Sketch { .. })) && lit_features.contains(&f.id))
    {
        Mark::Branch
    } else {
        Mark::None
    };
    if !flat {
        let r = node_row(
            rows,
            Spec { key: &key, ..Default::default() },
            Row { depth, fold: Some(open), icon: "folder", label, status, status_tip: tip.as_ref(), mark, ..Default::default() },
        );
        if r.fold || r.clicked {
            toggle(app, &key, compact);
        }
        if compact && let Some(at) = r.secondary {
            acts.menu = Some((at, Target::HistoryFolder));
        }
    }
    if !open {
        return;
    }
    // The rows below are drawn one level in from `depth`; without the folder they take its level.
    let depth = if flat { depth.saturating_sub(1) } else { depth };
    let indices = match current_model(app) {
        Some(model) if compact => model.history_features(&app.session, component).to_vec(),
        Some(model) => model.features.get(&component).cloned().unwrap_or_default(),
        None => app
            .session
            .doc
            .features
            .iter()
            .take(shown)
            .enumerate()
            .filter_map(|(i, f)| (f.component == component && (compact || !matches!(f.kind, FeatureKind::Sketch { .. }))).then_some(i))
            .collect(),
    };
    let here = Here { component, path, scope: &scope, body_row: None };
    let mark = |app: &SolveApp, index: usize| {
        let id = app.session.doc.features.get(index).map(|f| f.id);
        if id.is_some_and(|id| lit_features.contains(&id)) { Mark::Here } else { Mark::None }
    };
    // Only the rows in view, and one either side, are built; the others only take their place
    // (#14850). One order key buffer serves every row passed over.
    let mut window = Window::new(rows.ui());
    let mut key = String::new();
    if !compact {
        // The timeline folders as the History shows them: a header before the first row in each,
        // its rows one level in, and nothing of a closed folder but its header.
        let folders = app.session.doc.timeline_groups.clone();
        let mut around: Vec<ObjectId> = Vec::new();
        for index in indices.into_iter().take_while(|&index| index < shown) {
            let id = app.session.doc.features.get(index).map(|f| f.id);
            let chain = id.filter(|_| !folders.is_empty()).map(|id| folder_chain(&folders, id)).unwrap_or_default();
            let kept = around.iter().zip(&chain).take_while(|(a, b)| a == b).count();
            around.truncate(kept);
            let mut hidden = around.iter().any(|folder| !crate::timeline_folders::is_open(app, *folder, true));
            for &folder in chain.get(kept..).unwrap_or_default() {
                if !hidden && let Some(folder) = folders.iter().find(|f| f.id == folder) {
                    window.catch_up(rows.ui());
                    folder_row(app, rows, folder, depth + 1 + around.len(), None);
                    window.catch_up(rows.ui());
                }
                hidden = hidden || !crate::timeline_folders::is_open(app, folder, true);
                around.push(folder);
            }
            if hidden {
                continue;
            }
            let depth = depth + around.len();
            if window.builds() {
                window.catch_up(rows.ui());
                let _ = feature_row(app, rows, acts, &here, index, depth + 1, None, mark(app, index), None);
                window.catch_up(rows.ui());
            } else {
                pass_over(app, rows, &here, (index, depth + 1), &mut window, &mut key);
            }
        }
        window.catch_up(rows.ui());
        return;
    }
    let n = app.session.doc.features.len();
    let marker = app.session.doc.marker.unwrap_or(n);
    let plan = history_plan(app, &indices, marker);
    // `plan` counts in the component's own features; a timeline position is a global index.
    let global = |at: usize| indices.get(at).copied().unwrap_or_else(|| indices.last().map_or(n, |last| last + 1));
    // Where the marker can be dropped: the top of each row (it and the sketches listed under it
    // first rolled back) and below the last. Every row has its slots, built or not.
    let mut slots: Vec<(f32, usize)> = Vec::new();
    // Where dragged rows can be dropped, as in the History at the left: these slots and one
    // before the marker, each with the folder the rows join (#9565).
    let drag_id = rows.ui().scope_id().with(("sc_browser_history_drag", &scope));
    let mut dragged = app.tree.content.current_mut().feature_drags.get(&drag_id).cloned();
    let mut drops: Vec<DropSlot> = Vec::new();
    // Each folder's header, which takes rows dropped on it, and its first feature's position.
    let mut headers: Vec<(Rect, ObjectId, usize)> = Vec::new();
    // The marker is drawn and dragged only in the active component's History: in every other
    // folder it would sit at the end of each one and clutter the tree. Another component rolled
    // back shows where with a faint marker that doesn't drag.
    let shows_marker = marker_here(app, component, path);
    let mut marker_resp = None;
    let mut faint_y = None;
    // The timeline folders as the vertical History has them (#7221): a header row before the
    // first row in each, its rows one level in, and nothing of a closed folder but its header.
    let folders = app.session.doc.timeline_groups.clone();
    // The folders around the previous row, outermost first; their headers are drawn.
    let mut around: Vec<ObjectId> = Vec::new();
    // The last row drawn: the first slot after it may end its folders (#24336).
    let mut above: Option<u64> = None;
    for row in &plan.rows {
        let index = global(row.index);
        let chain = folder_chain(&folders, row.feature);
        let kept = around.iter().zip(&chain).take_while(|(a, b)| a == b).count();
        around.truncate(kept);
        // The slot between the row above and this one's first header (or the row itself).
        let mut boundary = above;
        let mut hidden = around.iter().any(|folder| !crate::timeline_folders::is_open(app, *folder, true));
        for &folder in chain.get(kept..).unwrap_or_default() {
            if !hidden {
                // Rows dragged above the header land before the folder, in the one around it.
                let outside = DropSlot {
                    y: window.top,
                    position: global(row.slot.min(row.index)),
                    feature: None,
                    folder: around.last().copied(),
                    above: boundary,
                };
                boundary = None;
                if marker_resp.is_none() && faint_y.is_none() && index >= marker {
                    drops.push(outside);
                    window.catch_up(rows.ui());
                    if shows_marker {
                        marker_resp = Some(marker_row(app, rows.ui(), depth + 1));
                    } else {
                        faint_y = Some(faint_marker_row(app, rows.ui(), depth + 1));
                    }
                    window.catch_up(rows.ui());
                }
                // A marker drop above the header rolls back the whole folder.
                slots.push((window.top, global(row.slot)));
                drops.push(DropSlot { y: window.top, ..outside });
                // Headers are few: always built, like the marker row.
                if let Some(folder) = folders.iter().find(|f| f.id == folder) {
                    window.catch_up(rows.ui());
                    if let Some(rect) = folder_row(app, rows, folder, depth + 1 + around.len(), Some(&mut dragged)) {
                        headers.push((rect, folder.id, outside.position));
                    }
                    window.catch_up(rows.ui());
                }
                hidden = !crate::timeline_folders::is_open(app, folder, true);
            }
            around.push(folder);
        }
        if hidden {
            continue;
        }
        let depth = depth + around.len();
        let drop = DropSlot { y: window.top, position: global(row.slot.min(row.index)), feature: Some(row.feature), folder: None, above: boundary };
        above = Some(row.feature);
        if marker_resp.is_none() && faint_y.is_none() && index >= marker {
            drops.push(drop);
            // The marker row is always built: its drag must not lose its row.
            window.catch_up(rows.ui());
            if shows_marker {
                marker_resp = Some(marker_row(app, rows.ui(), depth + 1));
            } else {
                faint_y = Some(faint_marker_row(app, rows.ui(), depth + 1));
            }
            window.catch_up(rows.ui());
        }
        slots.push((window.top, global(row.slot)));
        drops.push(DropSlot { y: window.top, ..drop });
        // The same fold as in the vertical History, so it stays open when the layout changes; a
        // row without sketches listed under it has none.
        let fold = row.listed.iter().any(|listed| !listed.reference).then(|| is_open(app, &crate::timeline_left::sketches_key(row.feature), false));
        if window.builds() {
            window.catch_up(rows.ui());
            if feature_row(app, rows, acts, &here, index, depth + 1, fold, mark(app, index), Some(&mut dragged)) {
                toggle(app, &crate::timeline_left::sketches_key(row.feature), false);
            }
            window.catch_up(rows.ui());
        } else {
            pass_over(app, rows, &here, (index, depth + 1), &mut window, &mut key);
        }
        if fold != Some(true) {
            continue;
        }
        for listed in row.listed.iter().filter(|listed| !listed.reference) {
            let index = global(listed.index);
            if window.builds() {
                window.catch_up(rows.ui());
                let _ = feature_row(app, rows, acts, &here, index, depth + 2, None, mark(app, index), Some(&mut dragged));
                window.catch_up(rows.ui());
            } else {
                pass_over(app, rows, &here, (index, depth + 2), &mut window, &mut key);
            }
        }
    }
    let end = global(indices.len());
    if marker_resp.is_none() {
        drops.push(DropSlot { y: window.top, position: end, feature: None, folder: None, above });
    }
    window.catch_up(rows.ui());
    if shows_marker && marker_resp.is_none() {
        marker_resp = Some(marker_row(app, rows.ui(), depth + 1));
    }
    if !plan.rows.is_empty() {
        let bottom = rows.ui().cursor().min.y;
        slots.push((bottom, end));
        drops.push(DropSlot { y: bottom, position: end, feature: None, folder: None, above });
    }
    // Rows dropped above the marker, drawn or faint, stay built; with neither, every row is built.
    let marker_y = marker_resp.as_ref().map(|resp| resp.rect.center().y).or(faint_y).unwrap_or(f32::INFINITY);
    if let Some(resp) = &marker_resp {
        drag_marker(app, rows.ui(), resp, &slots, marker);
    }
    drag_rows(app, rows.ui(), &plan, drag_id, dragged, &drops, &headers, marker_y);
}

/// Whether this History folder is the active component's, the one the marker is shown in: the
/// active placement, or the component's first placement when no placement is picked.
fn marker_here(app: &SolveApp, component: u64, path: &[u64]) -> bool {
    let session = &app.session;
    if path.is_empty() {
        return session.active_component == component;
    }
    match session.active_occurrence_path.as_deref() {
        Some(active) => active == path,
        None => session.active_component == component && session.doc.first_path(component) == path,
    }
}

/// The Browser's model of the design as it is now: `None` while it is missing or made for
/// another, and the rows look up what they show without it.
fn current_model(app: &SolveApp) -> Option<&model::Model> {
    app.tree.model.as_ref().filter(|model| model.matches(&app.session))
}

/// A run of feature rows laid out without building the rows out of view (#14850). A row is built
/// only in the scroll area's visible band or one row either side of it; the others only take
/// their space, each run of them in one allocation. Every row's place, the rows after them and
/// the scroll height stay as if every row were built.
struct Window {
    /// The top of the next row.
    top: f32,
    /// A row's height, and the space after each row.
    height: f32,
    gap: f32,
    /// The visible band, one row wider on either side.
    band: egui::Rangef,
    /// The rows passed over whose space is not taken yet.
    passed: usize,
}

impl Window {
    fn new(ui: &egui::Ui) -> Self {
        let row = row_rect(ui);
        let gap = ui.spacing().item_spacing.y;
        let clip = ui.clip_rect();
        let reach = row.height() + gap;
        Window { top: row.top(), height: row.height(), gap, band: egui::Rangef::new(clip.top() - reach, clip.bottom() + reach), passed: 0 }
    }

    /// Whether the next row is built: it is in view, or next to it.
    fn builds(&self) -> bool {
        self.top <= self.band.max && self.top + self.height >= self.band.min
    }

    /// Pass over the next row: where it would be.
    fn pass(&mut self, ui: &egui::Ui) -> Rect {
        let rect = Rect::from_min_size(pos2(ui.cursor().min.x, self.top), vec2(ui.available_width(), self.height));
        self.passed += 1;
        self.top += self.height + self.gap;
        rect
    }

    /// Take the space of the rows passed over, and go on from the next row.
    fn catch_up(&mut self, ui: &mut egui::Ui) {
        if self.passed > 0 {
            let rows = self.passed as f32;
            ui.allocate_space(vec2(ui.available_width(), (rows * self.height + (rows - 1.0) * self.gap).max(0.0)));
            // As many automatic ids as the rows would have taken: the widgets after them (the
            // History's marker row) keep theirs while the rows scroll.
            ui.skip_ahead_auto_ids(self.passed - 1);
            self.passed = 0;
        }
        self.top = ui.cursor().min.y;
    }
}

/// A feature row out of view, passed over: it takes its place, its order key is remembered (so a
/// Shift range across it is whole), and a reveal waiting for it scrolls to where it is.
fn pass_over(app: &mut SolveApp, rows: &mut Rows<'_>, here: &Here, (index, depth): (usize, usize), window: &mut Window, key: &mut String) {
    let Some(id) = app.session.doc.features.get(index).map(|f| f.id) else { return };
    let rect = window.pass(rows.ui());
    write_order_key(here, id, key);
    app.tree.remember(key);
    rows.pass(node_id(key), depth, Selectable::Yes(0), rect);
    if app.tree.reveal_feature.is_some() || app.tree.timeline_reveal.is_some() {
        acknowledge_reveals(app, rows.ui(), here.path, id, rect);
    }
}

/// A feature row's key in the Browser's row order, written over `key`.
fn write_order_key(here: &Here, id: u64, key: &mut String) {
    use std::fmt::Write as _;
    key.clear();
    // A component placed twice lists its features under each placement: each row needs a key of
    // its own, or a click on the second placement's row is taken by the first's.
    let _ = match here.body_row {
        Some(row) => write!(key, "{row}/s:{id}"),
        None if here.path.is_empty() => write!(key, "f:{id}"),
        None => write!(key, "{}/f:{id}", here.scope),
    };
}

/// Whether feature `id` made bodies in `placement` ([`solidcraft_engine::Session::feature_bodies`])
/// and whether any of them is shown. With the model, their names are worked out once for each row
/// drawn rather than from every body of the design on every frame (#14850).
///
/// Last, the hidden folder or group that still keeps all those shown out of the view, by its key.
fn made_bodies_shown(app: &mut SolveApp, id: u64, placement: Option<(u64, &[u64])>) -> (bool, bool, Option<String>) {
    let session = &app.session;
    let hidden = &session.visibility.hidden_bodies;
    let shown = |names: &[String]| {
        let mut on = names.iter().filter(|name| !hidden.contains(name)).peekable();
        let visible = on.peek().is_some();
        let folders: Option<Vec<String>> = on.map(|name| session.body_hiding_folder(name)).collect();
        (!names.is_empty(), visible, folders.and_then(|keys| keys.into_iter().next()))
    };
    match app.tree.model.as_mut().filter(|model| model.matches(&app.session)) {
        Some(model) => shown(model.feature_bodies(id, placement)),
        None => shown(&app.session.feature_bodies(&[id], placement)),
    }
}

/// Find in Timeline, and with the history in the browser the History bar's own reveal, wait for
/// this feature's row at `rect`: scroll to it, until it is on screen.
fn acknowledge_reveals(app: &mut SolveApp, ui: &egui::Ui, path: &[u64], id: u64, rect: Rect) {
    let history = app.preferences.history_in_browser;
    if app.tree.content.browser_presentation()
        && app.tree.reveal_feature.as_ref().is_some_and(|target| target.id == id && target.path == path && target.history == history)
        && crate::semantic_content::scroll_acknowledged(ui, rect)
    {
        app.tree.reveal_feature = None;
    }
    if history && app.tree.timeline_reveal == Some(id) && crate::semantic_content::scroll_acknowledged(ui, rect) {
        app.tree.timeline_reveal = None;
    }
}

/// The features that built a body, one level in under its row (#11945): the feature rows the
/// Features folder draws, without dragging, each lit as there when the view lights it.
#[allow(clippy::too_many_arguments)]
pub(super) fn body_rows(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    acts: &mut Actions,
    component: u64,
    path: &[u64],
    body_row: &str,
    features: &[u64],
    depth: usize,
) {
    let scope = if path.is_empty() { format!("c{component}") } else { occurrence_key(path) };
    let here = Here { component, path, scope: &scope, body_row: Some(body_row) };
    let from_view = acts.lit.features_from_view(app);
    // A feature that built several bodies is listed under each: its rows' keys are their own
    // (`<body row>/s:<id>`), and so are their ids.
    for id in features {
        let position = match current_model(app) {
            Some(model) => model.position(&app.session, *id),
            None => app.session.doc.features.iter().position(|f| f.id == *id),
        };
        let Some(index) = position else { continue };
        let mark = if from_view.contains(&Some(*id)) { Mark::Here } else { Mark::None };
        let _ = feature_row(app, rows, acts, &here, index, depth, None, mark, None);
    }
}

/// A place in the browser's History where dragged rows can land: its height, the timeline
/// position they move to and the feature whose folder they join, else `folder` (`None`: the
/// timeline root). The feature's folder is looked up only for the slot the rows land on (#14850).
#[derive(Clone, Copy)]
struct DropSlot {
    y: f32,
    position: usize,
    feature: Option<u64>,
    folder: Option<ObjectId>,
    /// The row above when this slot is the first after it: the folders it is in and the slot is
    /// not end here, and dragging right keeps the rows in them (#24336).
    above: Option<u64>,
}

/// The folder rows dropped at `drop` join, `right` points right of where the drag started, and
/// how many folders past the slot's own that is. The slot's own folder is the next row's (or the
/// one around a header). At the first slot after a folder's last row, each step of the tree's
/// indent to the right keeps the rows in one more of the folders that end there, innermost last,
/// so a row can be dropped last in a folder (#24336); a drag straight up or down lands as before.
fn drop_group(folders: &[TimelineGroup], drop: DropSlot, right: f32) -> (Option<ObjectId>, usize) {
    let own = drop.feature.map_or(drop.folder, |feature| crate::timeline_left::group_for(folders, feature));
    let Some(above) = drop.above else { return (own, 0) };
    let chain = folder_chain(folders, above);
    // The folders the row above is in and the slot is not: those after the slot's own folder.
    let kept = own.and_then(|own| chain.iter().position(|folder| *folder == own)).map_or(0, |at| at + 1);
    if own.is_some() && kept == 0 {
        return (own, 0);
    }
    let ending = chain.get(kept..).unwrap_or_default();
    // A whole step per level, as in the History panel, so a slightly crooked drag stays put.
    let steps = (right / INDENT).floor().max(0.0) as usize;
    match steps.min(ending.len()) {
        0 => (own, 0),
        n => (ending.get(n - 1).copied().or(own), n),
    }
}

/// How much of a folder header's top and bottom still means the place before or after it.
const HEADER_EDGE: f32 = crate::ui_kit::TREE_ROW_HEIGHT / 4.0;

/// The timeline folders around `feature`, outermost first.
fn folder_chain(folders: &[TimelineGroup], feature: u64) -> Vec<ObjectId> {
    let mut chain = Vec::new();
    let mut current = folders.iter().find(|folder| folder.features.contains(&feature));
    while let Some(folder) = current {
        // A parent loop in a hostile design ends here.
        if chain.contains(&folder.id) || chain.len() > folders.len() {
            break;
        }
        chain.push(folder.id);
        current = folder.parent.and_then(|parent| folders.iter().find(|f| f.id == parent));
    }
    chain.reverse();
    chain
}

/// A timeline folder's header (#7221): the vertical History's fold, a click picks it, a double
/// or slow second click or F2 renames it in the row, and its menu is the vertical History's. In the
/// History (`drag`), a drag of the row moves the folder (#33865). Returns where the row is.
fn folder_row(app: &mut SolveApp, rows: &mut Rows<'_>, folder: &TimelineGroup, depth: usize, drag: Option<&mut Option<FeatureDrag>>) -> Option<Rect> {
    let open = crate::timeline_folders::is_open(app, folder.id, true);
    let selected = app.tree.picked_timeline_groups.contains(&folder.id);
    let icon = crate::timeline::folder_kind_icon(app, folder.id).unwrap_or("feature_group");
    let key = format!("{}{}", crate::timeline_folders::KEY, folder.id);
    // Closed, it carries the worst mark of its features, as in the vertical History (#8592).
    let (status, tip) = if open {
        (None, None)
    } else {
        let features = crate::timeline::worst_status(app, &crate::timeline_left::folder_features(app, &[folder.id]));
        let joints = crate::dialogs_assembly::worst_joint_status(app, &crate::timeline_folders::joints_within(&app.session.doc, folder.id));
        crate::dialogs_assembly::worse_status(features, joints)
    };
    let r = node_row(
        rows,
        Spec { key: &key, item: true, class: crate::browser::class::HISTORY_FOLDER, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            icon,
            label: &folder.name,
            name: true,
            rename: true,
            selected,
            status,
            status_tip: tip.as_ref(),
            ..Default::default()
        },
    );
    if let Some(rect) = r.rect {
        crate::scenario::publish_handle(&format!("browser-history-folder:{}", folder.name), rect.center());
    }
    let what = crate::context_menu::RenameWhat::TimelineGroup(folder.id);
    // F2 and New Folder start the rename before the row is known (the vertical History's own
    // menu marks it inline without a row); the row takes it over. Beside a History, which shows
    // the folder too, the rename stays where it was started.
    let takes_over = app.preferences.history_in_browser;
    if let Some(rename) =
        app.menu.rename.as_mut().filter(|rename| takes_over && rename.what == what && (!rename.inline || rename.inline_id.is_none()))
    {
        rename.inline = true;
        rename.inline_id = r.row_id;
        rename.focused = false;
    }
    if r.fold {
        crate::timeline_folders::set_open(app, folder.id, !open);
    } else if r.double && crate::timeline::edit_weld_part(app, folder.id) {
        // (a weld-on part opens as a feature does)
    } else if r.slow_rename || r.double {
        start_inline_rename(app, what.clone(), r.name_at());
    } else if r.clicked || (r.secondary.is_some() && !selected) {
        pick_folder(app, rows.ui(), folder.id, r.keyed);
    }
    inline_rename(app, rows.ui(), r.name_at(), &folder.name);
    if let Some(resp) = &r.resp
        && (crate::ui_kit::Menu::context_active(resp))
    {
        let mut menu = vec![crate::ui_kit::Item::action("rename_folder", "Rename Folder", "rename")];
        menu.extend(crate::timeline::edit_holes_item(app, folder.id));
        menu.push(crate::ui_kit::Item::sep());
        menu.extend(crate::timeline_left::selection_items(app, false));
        if let Some(picked) = crate::ui_kit::Menu::context_items(resp, &menu) {
            if picked.id == "rename_folder" {
                start_inline_rename(app, what.clone(), r.name_at());
            } else if !crate::timeline::run_holes_item(app, &picked) {
                crate::timeline_left::run_selection_item(app, &picked);
            }
        }
    }
    if let Some(drag) = drag
        && !r.on_control
        && let Some(resp) = r.resp.as_ref().filter(|resp| resp.drag_started())
        && !app.menu.rename.as_ref().is_some_and(|rename| rename.inline && rename.what == what)
        && let Some(source) = crate::semantic_content::current_source(app)
    {
        let origin_x = drag_origin_x(rows.ui(), resp);
        let (features, groups) = crate::timeline_left::drag_folders(app, folder.id);
        *drag = Some(FeatureDrag { source, features, groups, origin_x });
    }
    r.rect
}

/// Where across the rows the drag of `resp` started.
fn drag_origin_x(ui: &egui::Ui, resp: &egui::Response) -> f32 {
    ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).map_or(0.0, |p| p.x)
}

/// Pick a folder as the vertical History does: on its own, or added and taken away with Ctrl.
fn pick_folder(app: &mut SolveApp, ui: &egui::Ui, folder: ObjectId, keyed: bool) {
    let mods = ui.input(|i| i.modifiers);
    if !keyed && (mods.command || mods.ctrl) {
        if let Some(at) = app.tree.picked_timeline_groups.iter().position(|id| *id == folder) {
            app.tree.picked_timeline_groups.remove(at);
        } else {
            app.tree.picked_timeline_groups.push(folder);
        }
        return;
    }
    crate::browser::let_go_of_picks(app);
    app.tree.picked_timeline_groups.clear();
    app.tree.picked_timeline_groups.push(folder);
    let _ = app.run("select.clear", json!({}));
}

/// Where a history row is drawn: its component and placement.
struct Here<'a> {
    component: u64,
    path: &'a [u64],
    scope: &'a str,
    /// The body row a feature row is listed under (#11945): its row-order key is then its own,
    /// `<body row>/s:<id>`, so a feature listed under two bodies is a range end at each row.
    body_row: Option<&'a str>,
}

/// The component's history rows, `indices` its features' timeline positions: with Sketches:
/// Under their feature, each sketch listed under the feature built from it as the vertical
/// History lists it (`history_rows`, without reference rows); otherwise in creation order.
fn history_plan(app: &SolveApp, indices: &[usize], marker: usize) -> HistoryRows {
    let doc = &app.session.doc;
    let features: Vec<HistoryFeature> = indices.iter().filter_map(|index| doc.features.get(*index)).map(HistoryFeature::of).collect();
    if !crate::timeline_left::nests(app) {
        return HistoryRows::in_order(features.iter().map(|feature| (feature.id, feature.sketch)));
    }
    let local = indices.iter().take_while(|index| **index < marker).count();
    crate::history_rows::rows(&features, &doc.timeline_groups, (local < features.len()).then_some(local), false)
}

/// What a selected history row lights up: a feature's sketches, and the features built from a
/// selected sketch.
fn lit_by_selection(app: &SolveApp) -> BTreeSet<u64> {
    let mut lit = BTreeSet::new();
    let doc = &app.session.doc;
    for selection in &app.session.selection {
        let Sel::Feature { id } = selection else { continue };
        let Some(feature) = doc.feature(*id) else { continue };
        if matches!(feature.kind, FeatureKind::Sketch { .. }) {
            lit.extend(doc.features.iter().filter(|f| f.kind.input_sketches().contains(id)).map(|f| f.id));
        } else {
            lit.extend(feature.kind.input_sketches());
        }
    }
    lit
}

/// Show only matching feature rows, reusing their normal selection and edit behavior.
fn search_rows(app: &mut SolveApp, rows: &mut Rows<'_>, component: u64, path: &[u64], depth: usize, acts: &mut Actions) {
    if app.tree.search.hits().and_then(|hits| hits.feature_ids(path)).is_none() {
        return;
    }
    let scope = if path.is_empty() { format!("c{component}") } else { occurrence_key(path) };
    let key = format!("{scope}/features");
    let open = is_open(app, &key, false);
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row { depth, fold: Some(open), icon: "folder", label: tr!("ui.features"), dim: true, ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, &key, false);
    }
    if !open {
        return;
    }
    let Some(ids) = app.tree.search.hits().and_then(|hits| hits.feature_ids(path)) else { return };
    let features = &app.session.doc.features;
    // Only an open folder needs its indices. The current model already indexes
    // the component's non-sketch features in history order.
    let indices: Vec<usize> = match current_model(app) {
        Some(model) => model
            .features
            .get(&component)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&index| features.get(index).is_some_and(|feature| ids.contains(&feature.id)))
            .collect(),
        None => features
            .iter()
            .enumerate()
            .filter_map(|(index, feature)| (feature.component == component && ids.contains(&feature.id)).then_some(index))
            .collect(),
    };
    let here = Here { component, path, scope: &scope, body_row: None };
    let mut window = Window::new(rows.ui());
    let mut order_key = String::new();
    for index in indices {
        if window.builds() {
            window.catch_up(rows.ui());
            let _ = feature_row(app, rows, acts, &here, index, depth + 1, None, Mark::None, None);
            window.catch_up(rows.ui());
        } else {
            pass_over(app, rows, &here, (index, depth + 1), &mut window, &mut order_key);
        }
    }
    window.catch_up(rows.ui());
}

/// One feature or sketch row; returns whether its fold arrow was clicked.
#[allow(clippy::too_many_arguments)]
fn feature_row(
    app: &mut SolveApp,
    rows: &mut Rows<'_>,
    acts: &mut Actions,
    here: &Here,
    index: usize,
    depth: usize,
    fold: Option<bool>,
    mark: Mark,
    drag: Option<&mut Option<FeatureDrag>>,
) -> bool {
    let Some(feature) = app.session.doc.features.get(index) else { return false };
    #[cfg(test)]
    ROWS_WORKED.with(|n| n.set(n.get() + 1));
    let (component, path) = (here.component, here.path);
    let (id, label, icon) = (feature.id, feature.name.clone(), crate::timeline::icon_of(&feature.kind));
    let is_sketch = matches!(feature.kind, FeatureKind::Sketch { .. });
    let transfer_tip = crate::timeline::transfer_tip(&app.session.doc, &feature.kind);
    let is_construction = feature.kind.is_construction();
    let sketch = crate::timeline::TimelineKind::of(&feature.kind).profile_sketch();
    // Behind the history marker or suppressed: not built, drawn faint as in the timeline.
    let dim = feature.suppressed || app.session.doc.marker.is_some_and(|marker| index >= marker);
    // A feature picked by its geometry (a face or edge of it chosen in the view) shows as
    // selected in the tree, as NX marks the feature of a picked face; the session's selection
    // stays the face or edge.
    let [_, picked] = acts.lit.features_from_view(app);
    let chosen = app.session.selection.iter().any(|s| crate::timeline::feature_of_sel(&app.session.doc, s) == Some(id));
    let by_geometry = !chosen && picked == Some(id);
    let selected = chosen || by_geometry;
    let mut order_key = String::new();
    write_order_key(here, id, &mut order_key);
    app.tree.remember(&order_key);
    // The sketch button names the sketch it opens (#20405).
    let sketch_tip = sketch.map(|s| crate::timeline::profile_sketch_tip(app, s.0).unwrap_or_else(|| "Edit Profile Sketch".to_string()));
    let action = sketch_tip.as_deref().map(|tip| ("sketch", tip));
    // A sketch row has the eye its Sketches folder row has. A construction plane, axis or point has
    // its own visibility in the design Origin. A feature's eye shows and hides the bodies it made
    // (#5099); a component listed on its own stands for all of its placements.
    let placement = (component == 0 || !path.is_empty()).then_some((component, path));
    let item_folder = |folder: &str| {
        let (component, path) = placement?;
        app.session.item_hiding_folder(&solidcraft_engine::Session::folder_scope(path), component, folder, &id.to_string())
    };
    let (has_bodies, visible, hiding) = if is_sketch {
        // The open sketch is drawn even in a hidden folder.
        let drawn_open = solidcraft_engine::view::open_sketch_drawn_at(&app.session, id, path);
        (false, super::sketch_visible_at(app, id, Some(path)), item_folder("sketches").filter(|_| !drawn_open))
    } else if is_construction {
        (false, !app.session.visibility.hidden_origin.contains(&label), item_folder("construction"))
    } else {
        made_bodies_shown(app, id, placement)
    };
    let eye = (is_sketch || is_construction || has_bodies).then_some(visible);
    // Its folder's eye is off: the row fades as the item's row in that folder does, and says why.
    let eye_note = hiding.filter(|_| visible).map(|key| crate::browser::hidden_by_folder(app, &key));
    let status = match current_model(app) {
        Some(model) => model.status(app, id),
        None => crate::timeline::feature_status(app, id),
    };
    let tip = status.and_then(|_| crate::timeline::feature_tip(app, id));
    // A sketch row shows its solve state as its Sketches folder row does (#22185): the icon in
    // the state's colour and the state in the tooltip. Read from the solves the model holds.
    let sketch_state = (is_sketch && app.preferences.sketch_state_icons)
        .then(|| app.session.model.state().sketch(id).map(crate::sketch_state::SketchState::of))
        .flatten();
    // A body transfer says what it moves and from where to where (#26732).
    let state_tip = sketch_state.map(crate::sketch_state::SketchState::text).or(transfer_tip);
    let ink = is_sketch.then(|| crate::sketch_state::icon_ink(app, id, sketch_state, &Tokens::get())).flatten();
    // With marks on (Preferences › Sketch), a sketch's name follows its state's mark: (-) or (+).
    // Scripts and the rename box keep the name alone.
    let marked = (is_sketch && app.preferences.sketch_state_marks)
        .then(|| {
            crate::sketch_state::SketchState::marked(app.session.model.state().sketch(id).map(crate::sketch_state::SketchState::of), true, &label)
        })
        .flatten();
    let shift = marked.as_ref().map_or(0, |shown| shown.len().saturating_sub(label.len()));
    // A cut feature has a dashed outline until Paste moves it.
    let cut = app.cut.features.contains(&id);
    let r = node_row(
        rows,
        Spec { key: &order_key, item: true, ..Default::default() },
        Row {
            depth,
            fold,
            eye,
            eye_note: eye_note.as_deref(),
            icon,
            icon_ink: ink,
            tip: state_tip.as_deref(),
            label: marked.as_deref().unwrap_or(&label),
            handle: marked.is_some().then_some(label.as_str()),
            name: true,
            rename: true,
            selected,
            emphasis: app
                .tree
                .search
                .hits()
                .filter(|h| h.feature_ids(path).is_some_and(|ids| ids.contains(&id)))
                .and_then(|h| h.span(&label))
                .map(|span| span.start + shift..span.end + shift),
            dim: dim || eye_note.is_some() || (!is_sketch && eye == Some(false)),
            cut,
            action,
            mark,
            status,
            status_tip: tip.as_ref(),
            ..Default::default()
        },
    );
    if r.eye && is_sketch {
        crate::browser::set_sketch_visible(app, id, !visible);
    } else if r.eye && is_construction {
        let _ = app.run("browser.visibility", json!({ "items": [id], "visible": !visible }));
    } else if r.eye {
        let mut p = json!({"visible": !visible, "features": [id]});
        if !path.is_empty() {
            p["path"] = json!(path);
        }
        let _ = app.run("browser.visibility", p);
    }
    if r.action
        && let Some(sketch) = sketch
    {
        app.edit_sketch(sketch.0);
        return false;
    }
    let scope = here.scope;
    if let Some(rect) = r.rect {
        crate::scenario::publish_handle(&format!("row:browser-feature:{scope}:{id}"), rect.center());
        if let Some(at) = r.eye_at {
            crate::scenario::publish_handle(&format!("eye:browser-feature:{scope}:{id}"), at);
        }
        acknowledge_reveals(app, rows.ui(), path, id, rect);
    }
    if r.slow_rename {
        click_select(app, r.how.as_ref(), Some(Sel::Feature { id }));
        start_inline_rename(app, crate::context_menu::RenameWhat::Feature(id), r.name_at());
    } else if r.double {
        // Inside a placement, the feature's component is active while it is edited, and the one
        // active before comes back when the editor ends (#12720).
        app.edit_feature_in(id, Some((component, path)));
    } else if r.clicked && !crate::timeline::pick_feature_into_dialog(app, id, rows.ui().input(|i| i.modifiers)) {
        // An open dialog whose active input takes features (a pattern, the chat's picker) gets the
        // row, as in the other History layouts (#13170).
        if !matches!(r.how, Some(How::Toggle | How::RangeAdd(_))) {
            app.tree.picked_timeline_groups.clear();
        }
        click_select(app, r.how.as_ref(), Some(Sel::Feature { id }));
    }
    inline_rename(app, rows.ui(), r.name_at(), &label);
    if r.hovered {
        acts.hover_feature = Some(id);
        acts.hovered = true;
    }
    if let Some(at) = r.secondary {
        // A right-click on a feature or sketch outside the selection selects it first, as in
        // both History layouts, so the menu's Copy and Delete act on the same features.
        if !app.session.selection.contains(&Sel::Feature { id }) {
            click_select(app, None, Some(Sel::Feature { id }));
        }
        acts.menu = Some((at, if is_sketch { Target::Sketch { id } } else { Target::Feature { id } }));
    }
    // In the History: a drag of the row (not of its fold arrow or eye) moves the feature (#9565).
    if let Some(drag) = drag
        && !r.on_control
        && let Some(resp) = r.resp.as_ref().filter(|resp| resp.drag_started())
        && let Some(source) = crate::semantic_content::current_source(app)
    {
        let origin_x = drag_origin_x(rows.ui(), resp);
        let features = crate::timeline_left::drag_features(app, id, selected);
        // Folders picked with the feature move with it, as in the vertical History.
        *drag = Some(FeatureDrag { source, features, groups: app.tree.picked_timeline_groups.clone(), origin_x });
    }
    r.fold
}

/// The history marker between the rows, as in the vertical timeline.
fn marker_row(app: &SolveApp, ui: &mut egui::Ui, depth: usize) -> egui::Response {
    #[cfg(test)]
    MARKERS_DRAWN.with(|n| n.set(n.get() + 1));
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), t.space_12), Sense::drag());
    crate::semantic_content::record_capture(ui, &response);
    let line = Rect::from_min_max(pos2(rect.left() + 2.0 + depth as f32 * INDENT, rect.top()), rect.max);
    crate::ui_kit::history_marker(ui.painter(), line, true, crate::workspace::tab_accent(&t, &app.ui.tab));
    crate::scenario::publish_handle("browser:rollback", rect.center());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    response.backing_on_hover_text(tr!("ui.history_marker_tip"))
}

/// The marker as it cuts an inactive component's History: faint, as the rows behind it, and it
/// doesn't drag (the active component's History has the one that does). Gives its centre.
fn faint_marker_row(app: &SolveApp, ui: &mut egui::Ui, depth: usize) -> f32 {
    #[cfg(test)]
    FAINT_MARKERS_DRAWN.with(|n| n.set(n.get() + 1));
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.space_12), Sense::hover());
    let line = Rect::from_min_max(pos2(rect.left() + 2.0 + depth as f32 * INDENT, rect.top()), rect.max);
    let accent = crate::workspace::tab_accent(&t, &app.ui.tab);
    let faint = solidcraft_theme::TabAccent { color: accent.color.gamma_multiply(FAINT_MARKER_OPACITY), ..accent };
    crate::ui_kit::history_marker(ui.painter(), line, true, faint);
    rect.center().y
}

/// How strongly the faint marker is drawn: as the tree's dimmed icons.
const FAINT_MARKER_OPACITY: f32 = 0.4;

/// Dragging the marker shows where it lands; letting go rolls the history there, through the
/// timeline's own command.
fn drag_marker(app: &mut SolveApp, ui: &egui::Ui, resp: &egui::Response, slots: &[(f32, usize)], marker: usize) {
    if !resp.dragged() && !resp.drag_stopped() {
        return;
    }
    let Some(pointer) = ui.ctx().pointer_latest_pos() else { return };
    // Held near the rows' top or bottom edge, the drag scrolls them (#30727).
    if resp.dragged() && crate::ui_kit::in_held_drag_reach(ui, pointer) {
        crate::ui_kit::held_drag_scroll(ui, pointer, true);
    }
    let y = pointer.y;
    let Some(&(slot_y, position)) = slots.iter().min_by(|a, b| (a.0 - y).abs().total_cmp(&(b.0 - y).abs())) else { return };
    if resp.dragged() && position != marker {
        let accent = solidcraft_theme::TabAccent::current(ui.ctx()).color;
        ui.painter().hline(resp.rect.left() + 4.0..=resp.rect.right() - 4.0, slot_y, Stroke::new(2.0, accent));
    }
    if resp.drag_stopped()
        && position != marker
        && crate::semantic_content::current_source(app).is_some_and(|source| crate::semantic_content::source_present(app, source))
        && crate::semantic_content::claim_action(ui, resp.id)
    {
        let n = app.session.doc.features.len();
        let _ = app.run_heavy("timeline.roll_to", if position >= n { json!({}) } else { json!({ "position": position }) });
    }
}

/// Dragging feature and folder rows shows where they land with the History's drop bar; letting go
/// moves them with the History's own move, before or behind the marker by the side of it they land
/// on. On a folder's header they go into the folder: first when it is open, last when it is closed.
#[allow(clippy::too_many_arguments)]
fn drag_rows(
    app: &mut SolveApp,
    ui: &egui::Ui,
    plan: &HistoryRows,
    drag_id: egui::Id,
    dragged: Option<FeatureDrag>,
    drops: &[DropSlot],
    headers: &[(Rect, ObjectId, usize)],
    marker_y: f32,
) {
    let Some(drag) = dragged else { return };
    if !crate::semantic_content::source_present(app, drag.source) {
        app.tree.content.current_mut().feature_drags.remove(&drag_id);
        return;
    }
    let (released, down) = ui.input(|i| (i.pointer.any_released(), i.pointer.any_down()));
    if released || !down {
        app.tree.content.current_mut().feature_drags.remove(&drag_id);
    }
    if !released && !down {
        return;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    // Held near the rows' top or bottom edge, the drag scrolls them, so the rows can be dropped
    // where they were out of view (#30727).
    if !released
        && let Some(p) = ui.ctx().pointer_latest_pos()
        && crate::ui_kit::in_held_drag_reach(ui, p)
    {
        crate::ui_kit::held_drag_scroll(ui, p, true);
    }
    // Only over the History's rows: let go anywhere else, nothing moves.
    let reach = crate::ui_kit::TREE_ROW_HEIGHT;
    let (top, bottom) = drops.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(top, bottom), drop| (top.min(drop.y), bottom.max(drop.y)));
    let slot = ui
        .ctx()
        .pointer_latest_pos()
        .filter(|p| ui.max_rect().x_range().contains(p.x) && p.y >= top - reach && p.y <= bottom + reach)
        .and_then(|p| drops.iter().min_by(|a, b| (a.y - p.y).abs().total_cmp(&(b.y - p.y).abs())).copied());
    let right = ui.ctx().pointer_latest_pos().map_or(0.0, |p| p.x - drag.origin_x);
    let folders = &app.session.doc.timeline_groups;
    // A folder never goes into itself or a folder in it.
    let holds = |target: ObjectId| crate::timeline_left::can_hold(folders, &drag.groups, target);
    // On a header, but for the edges that stay the places before and after it.
    let header = slot
        .and(ui.ctx().pointer_latest_pos())
        .and_then(|p| headers.iter().find(|(rect, ..)| rect.shrink2(vec2(0.0, HEADER_EDGE)).y_range().contains(p.y)).copied());
    if released {
        if let Some((rect, folder, first)) = header {
            if holds(folder) {
                let last = || {
                    let inside = crate::timeline_left::folder_features(app, &[folder]);
                    inside.last().and_then(|id| app.session.doc.feature_index(*id))
                };
                // In a closed folder the marker may stand above its last feature, which the rows
                // follow: they are active or rolled back as that one.
                let (position, active) = match last().filter(|_| !crate::timeline_folders::is_open(app, folder, true)) {
                    Some(last) => (last + 1, app.session.doc.marker.is_none_or(|marker| last < marker)),
                    None => (first, rect.center().y < marker_y),
                };
                crate::timeline_left::drop_items(app, plan, &drag.features, &drag.groups, Some(folder), position, active);
            }
        } else if let Some(drop) = slot {
            let (group, _) = drop_group(folders, drop, right);
            if group.is_none_or(holds) {
                crate::timeline_left::drop_items(app, plan, &drag.features, &drag.groups, group, drop.position, drop.y < marker_y);
            }
        }
        return;
    }
    if let Some((rect, folder, _)) = header {
        if holds(folder) {
            let t = Tokens::get();
            ui.painter().rect_stroke(rect.shrink(1.0), t.radius_sm.saturating_sub(1), Stroke::new(2.0, t.sketch_accent), egui::StrokeKind::Inside);
        }
    } else if let Some(drop) = slot
        && let (group, steps) = drop_group(folders, drop, right)
        && group.is_none_or(holds)
    {
        let rect = ui.max_rect();
        // Kept in a folder at its end, the bar starts one step in per folder (#24336).
        crate::ui_kit::history_drop_bar(
            ui.painter(),
            Rect::from_min_max(pos2((rect.left() + 4.0 + steps as f32 * INDENT).min(rect.right() - 5.0), drop.y), pos2(rect.right() - 5.0, drop.y)),
            true,
            Tokens::get().sketch_accent,
        );
    }
    app.tree.content.current_mut().feature_drags.insert(drag_id, drag);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn feature_rows(h: &mut Harness, cache: &str) -> Vec<String> {
        h.app.tree.model = match cache {
            "current" => Some(model::Model::new(&h.app.session)),
            "stale" => Some(model::Model::new(&solidcraft_engine::Session::default())),
            _ => None,
        };
        h.app.tree.expanded.insert("c0/features".into());
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
        h.ctx
            .run_ui(raw, |ui| {
                use crate::semantic_content::{self, ContentOwner, ContentRequest};
                semantic_content::begin(&mut h.app, ui.ctx());
                semantic_content::render_scope(&mut h.app, ui, ContentOwner::BROWSER, ContentRequest::Browser { shrink_height: false }, |app, ui| {
                    let mut actions = Actions::default();
                    present(app, ui, &mut actions, (false, true), |app, panel, actions| rows(app, panel, 0, &[], 0, actions));
                    actions
                });
                semantic_content::finalize(&mut h.app, ui.ctx());
            })
            .textures_delta
            .clear();
        drawn_rows().into_iter().map(|(label, ..)| label).collect()
    }

    /// `n` construction planes, cheap features of the design's own Features folder (its
    /// Construction folder, which lists them too, folded away): their ids and names.
    fn planes(h: &mut Harness, n: usize) -> (Vec<u64>, Vec<String>) {
        let names: Vec<String> = (0..n).map(|i| format!("Plane{i}")).collect();
        let ids = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let made = h.app.run("construct.plane.offset", json!({"base":"XY","offset":i + 1,"name":name})).unwrap();
                made["feature"].as_u64().unwrap()
            })
            .collect();
        h.app.tree.collapsed.insert("c0/construction".into());
        (ids, names)
    }

    /// The design's Features rows in a scroll area 300 points tall, scrolled `offset` points down:
    /// the scroll height, the feature rows built in the last pass, and the rows drawn.
    fn rows_in_view(h: &mut Harness, offset: f32) -> (f32, usize, Vec<crate::semantic_content::DrawnRow>) {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
        let mut height = 0.0;
        h.ctx
            .run_ui(raw, |ui| {
                use crate::semantic_content::{self, ContentOwner, ContentRequest};
                ROWS_WORKED.with(|n| n.set(0));
                semantic_content::begin(&mut h.app, ui.ctx());
                semantic_content::render_scope(&mut h.app, ui, ContentOwner::BROWSER, ContentRequest::Browser { shrink_height: false }, |app, ui| {
                    prepare_model(app);
                    let mut actions = Actions::default();
                    let scrolled = egui::ScrollArea::vertical().max_height(300.0).vertical_scroll_offset(offset).show(ui, |ui| {
                        present(app, ui, &mut actions, (false, true), |app, panel, actions| rows(app, panel, 0, &[], 0, actions));
                    });
                    height = scrolled.content_size.y;
                    actions
                });
                semantic_content::finalize(&mut h.app, ui.ctx());
            })
            .textures_delta
            .clear();
        (height, ROWS_WORKED.with(std::cell::Cell::get), drawn_rows())
    }

    /// #14850: in a long Features folder only the rows in view, and one either side, are built.
    /// The rows passed over still take their place and keep it in the row order, so the scroll
    /// height, where each row is drawn and the last row are as when every row was built.
    #[test]
    fn only_the_feature_rows_in_view_are_built_in_a_long_folder() {
        let mut h = Harness::new();
        let (ids, names) = planes(&mut h, 240);
        h.app.tree.expanded.insert("c0/features".into());
        let row = crate::ui_kit::TREE_ROW_HEIGHT;
        // The folder's own row, then a row for each feature.
        let full = (names.len() + 1) as f32 * row;
        let in_view = (300.0 / row).ceil() as usize + 1;
        let (height, worked, drawn) = rows_in_view(&mut h, 0.0);
        assert_eq!(height, full, "every row takes its place");
        assert!(worked + 1 >= in_view && worked <= in_view + 1, "{worked} feature rows built, {in_view} rows in view");
        let order = h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.clone();
        assert_eq!(order, ids.iter().map(|id| format!("f:{id}")).collect::<Vec<_>>(), "every row keeps its place in the row order");
        let top = drawn.first().map(|(label, rect, ..)| (label.clone(), rect.top())).unwrap();
        assert_eq!(top.0, "Features");
        for offset in [full / 2.0 + 7.0, full - 300.0] {
            let (height, worked, drawn) = rows_in_view(&mut h, offset);
            assert_eq!(height, full, "scrolled {offset}");
            assert!(worked <= in_view + 2, "scrolled {offset}: {worked} feature rows built, {in_view} rows in view");
            assert!(drawn.len() + 1 >= in_view, "scrolled {offset}: {drawn:?}");
            for (label, rect, ..) in &drawn {
                let at = names.iter().position(|name| name == label).unwrap() + 1;
                assert!((rect.top() - (top.1 + at as f32 * row - offset)).abs() < 0.01, "scrolled {offset}: {label} at {rect:?}");
            }
            if offset == full - 300.0 {
                let (label, rect, ..) = drawn.last().unwrap();
                assert_eq!(label, names.last().unwrap(), "the last row ends the folder");
                assert!((rect.bottom() - (top.1 + 300.0)).abs() < 0.01, "and the view: {rect:?}");
            }
        }
    }

    /// #5099: a feature row's eye shows and hides the bodies the feature made.
    #[test]
    fn a_feature_rows_eye_hides_the_bodies_it_made() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
        h.app.tree.expanded.insert("c0/features".into());
        h.settle();
        h.step(&json!({"click":{"handle":"eye:Box1"}})).unwrap();
        assert_eq!(h.app.session.visibility.hidden_bodies, ["Plate"]);
        h.step(&json!({"click":{"handle":"eye:Box1"}})).unwrap();
        assert!(h.app.session.visibility.hidden_bodies.is_empty());
    }

    /// #31675: V on a selected feature row hides and shows the bodies it made, as its eye does.
    #[test]
    fn v_on_a_selected_feature_row_hides_the_bodies_it_made() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
        h.app.tree.expanded.insert("c0/features".into());
        h.settle();
        h.step(&json!({"click":{"handle":"row:Box1"}})).unwrap();
        h.step(&json!({"key":"V"})).unwrap();
        assert_eq!(h.app.session.visibility.hidden_bodies, ["Plate"]);
        h.step(&json!({"key":"V"})).unwrap();
        assert!(h.app.session.visibility.hidden_bodies.is_empty());
    }

    /// A construction plane feature row has an eye to show and hide it in the viewport.
    #[test]
    fn a_construction_plane_feature_row_has_an_eye_to_show_and_hide_it() {
        let mut h = Harness::new();
        let made = h.app.run("construct.plane.offset", json!({"base":"XY","offset":10,"name":"WorkPlane"})).unwrap();
        let row = format!("row:browser-feature:c0:{}", made["feature"].as_u64().unwrap());
        h.app.tree.expanded.insert("c0/features".into());
        h.settle();
        assert!(crate::scenario::handle_at("eye:WorkPlane").is_some(), "plane row has an eye handle");
        h.step(&json!({"click":{"handle":"eye:WorkPlane"}})).unwrap();
        assert_eq!(h.app.session.visibility.hidden_origin, ["WorkPlane"]);
        h.step(&json!({"click":{"handle":"eye:WorkPlane"}})).unwrap();
        assert!(h.app.session.visibility.hidden_origin.is_empty());

        // Pressing V on a selected plane row also toggles visibility.
        h.step(&json!({"click":{"handle": row}})).unwrap();
        h.step(&json!({"key":"V"})).unwrap();
        assert_eq!(h.app.session.visibility.hidden_origin, ["WorkPlane"]);
        h.step(&json!({"key":"V"})).unwrap();
        assert!(h.app.session.visibility.hidden_origin.is_empty());
    }

    /// A construction plane's Features row has the eye its Construction folder row has, on that
    /// row (#15843).
    #[test]
    fn a_construction_feature_rows_eye_is_on_its_row() {
        let mut h = Harness::new();
        let id = h.app.run("construct.plane.offset", json!({"base":"XY","offset":5,"name":"Lid"})).unwrap()["feature"].as_u64().unwrap();
        h.app.tree.expanded.insert("c0/features".into());
        h.settle();
        let row = crate::scenario::handle_at(&format!("row:browser-feature:c0:{id}")).unwrap();
        let eye = crate::scenario::handle_at("eye:Lid").expect("the plane's Features row has an eye");
        assert!((eye.y - row.y).abs() < 2.0, "the eye is on the plane's Features row");
    }

    #[test]
    fn browser_feature_rows_stay_listed_after_manual_rollback() {
        let mut h = Harness::new();
        for name in ["Before", "After"] {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"name":name})).unwrap();
        }
        h.app.run("timeline.roll_to", json!({"position":1})).unwrap();
        for cache in ["current", "missing", "stale"] {
            assert_eq!(feature_rows(&mut h, cache), ["Features", "Before", "After"], "{cache}");
        }
        h.app.run("timeline.roll_to", json!({})).unwrap();
        for cache in ["current", "missing", "stale"] {
            assert_eq!(feature_rows(&mut h, cache), ["Features", "Before", "After"], "{cache}");
        }
    }

    #[test]
    fn browser_feature_rows_follow_the_editor_and_restore_the_manual_marker() {
        let mut h = Harness::new();
        let mut ids = Vec::new();
        for name in ["Before", "Edited", "After"] {
            ids.push(h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"name":name})).unwrap()["feature"].as_u64().unwrap());
        }
        h.app.run("timeline.roll_to", json!({"position":2})).unwrap();
        h.app.edit_feature(ids[1]);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()));
        for cache in ["current", "missing", "stale"] {
            assert_eq!(feature_rows(&mut h, cache), ["Features", "Before"], "{cache}");
            assert_eq!(shown_features(&h.app, true), 3, "history keeps all rows during editing");
        }
        crate::dialogs::cancel(&mut h.app);
        assert_eq!(h.app.session.doc.marker, Some(2));
        for cache in ["current", "missing", "stale"] {
            assert_eq!(feature_rows(&mut h, cache), ["Features", "Before", "Edited", "After"], "{cache}");
        }
        h.app.edit_feature(ids[0]);
        for cache in ["current", "missing", "stale"] {
            assert!(feature_rows(&mut h, cache).is_empty(), "{cache}: no feature precedes the editor");
        }
        crate::dialogs::cancel(&mut h.app);
    }

    #[test]
    fn browser_feature_sketch_only_has_one_sketch_row_and_no_features_folder() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Sketch1"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.tree.expanded.insert("c0/features".into());
        let saved = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.frames(2);
        let labels: Vec<_> = drawn_rows().into_iter().map(|(label, ..)| label).collect();
        assert_eq!(labels.iter().filter(|label| *label == "Sketch1").count(), 1, "{labels:?}");
        assert!(!labels.iter().any(|label| label == "Features"), "{labels:?}");
        for cache in ["current", "missing", "stale"] {
            assert!(feature_rows(&mut h, cache).is_empty(), "{cache}: sketch-only document has no Features folder");
        }
        assert_eq!(h.app.session.doc.to_json(), saved);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn browser_feature_mixed_history_filters_sketches_with_current_missing_and_stale_cache() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let extrude = h.app.run("solid.extrude", json!({"distance":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        let name = h.app.session.doc.feature(extrude).unwrap().name.clone();
        let saved = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        for cache in ["current", "missing", "stale"] {
            assert_eq!(feature_rows(&mut h, cache), ["Features".to_owned(), name.clone()], "{cache}");
        }
        h.frames(2);
        let labels: Vec<_> = drawn_rows().into_iter().map(|(label, ..)| label).collect();
        assert_eq!(labels.iter().filter(|label| *label == "Profile").count(), 1, "{labels:?}");
        assert!(labels.contains(&name), "{labels:?}");
        find_in_timeline(&mut h.app, extrude, "Plate");
        h.frames(2);
        assert!(h.app.tree.reveal_feature.is_none(), "the creator row was drawn and scrolled to");
        let at = h.call("ui.at", json!({"handle":format!("row:browser-feature:c0:{extrude}")}));
        assert_eq!(at["ok"], true, "{at}");
        assert_eq!(h.app.session.doc.to_json(), saved);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    /// A right-click on a feature row outside the selection selects that feature alone, so its
    /// menu acts on it; inside the selection it keeps the selection, and the menu's Copy and
    /// Delete both take every selected feature.
    #[test]
    fn browser_feature_right_click_selects_outside_and_keeps_inside() {
        let mut h = Harness::new();
        let ids: Vec<u64> = (0..4)
            .map(|i| {
                h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":format!("B{i}")})).unwrap()["feature"].as_u64().unwrap()
            })
            .collect();
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(2);
        let row = |id: u64| json!({"handle": format!("row:browser-feature:c0:{id}")});
        for id in &ids[..3] {
            h.step(&json!({"click": row(*id), "ctrl": true})).unwrap();
            h.frames(2);
        }
        h.step(&json!({"click": row(ids[3]), "button": "right"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection, [Sel::Feature { id: ids[3] }], "outside: the clicked feature alone");
        h.step(&json!({"widget": "Suppress"})).unwrap();
        h.settle();
        let suppressed: Vec<u64> = h.app.session.doc.features.iter().filter(|f| f.suppressed).map(|f| f.id).collect();
        assert_eq!(suppressed, [ids[3]]);

        h.step(&json!({"click": row(ids[0])})).unwrap();
        h.step(&json!({"click": row(ids[1]), "ctrl": true})).unwrap();
        h.step(&json!({"click": row(ids[1]), "button": "right"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection, [Sel::Feature { id: ids[0] }, Sel::Feature { id: ids[1] }], "inside keeps it");
        h.step(&json!({"widget": "Copy"})).unwrap();
        h.frames(2);
        let copied: Vec<&str> = h.app.session.clipboard.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(copied.len(), 2, "Copy takes both: {copied:?}");
        h.step(&json!({"click": row(ids[1]), "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Delete 2 Selected Features"})).unwrap();
        h.settle();
        let left: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        assert_eq!(left, ids[2..], "Delete takes the same two");

        // A row lit only by a picked face of its body counts as outside: the right-click
        // selects the feature itself.
        h.app.run("select.set", json!({"items": [{"type": "face", "body": "B2", "index": 0, "point": [0, 0, 0]}]})).unwrap();
        h.frames(2);
        h.step(&json!({"click": row(ids[2]), "button": "right"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection, [Sel::Feature { id: ids[2] }], "a picked face is not the feature");
    }

    /// The same for sketch rows, whose menu is the sketch's own: outside the selection a
    /// right-click selects the sketch alone; inside it Copy and Delete take every selected sketch.
    #[test]
    fn browser_sketch_right_click_selects_outside_and_keeps_inside() {
        let mut h = Harness::new();
        let ids: Vec<u64> = (0..3)
            .map(|i| {
                let id = h.app.run("sketch.create", json!({"plane":"XY","name":format!("S{i}")})).unwrap()["sketch"].as_u64().unwrap();
                h.app.run("sketch.circle.center", json!({"center":[i * 20, 0],"radius":3})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
                id
            })
            .collect();
        // The History in the browser lists each sketch as a row of its own.
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.frames(3);
        let row = |id: u64| json!({"handle": format!("row:browser-feature:c0:{id}")});
        h.step(&json!({"click": row(ids[0])})).unwrap();
        h.step(&json!({"click": row(ids[1]), "ctrl": true})).unwrap();
        h.step(&json!({"click": row(ids[2]), "button": "right"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection, [Sel::Feature { id: ids[2] }], "outside: the clicked sketch alone");
        h.step(&json!({"key": "Escape"})).unwrap();

        h.step(&json!({"click": row(ids[0])})).unwrap();
        h.step(&json!({"click": row(ids[1]), "ctrl": true})).unwrap();
        h.step(&json!({"click": row(ids[1]), "button": "right"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection, [Sel::Feature { id: ids[0] }, Sel::Feature { id: ids[1] }], "inside keeps it");
        h.step(&json!({"widget": "Copy"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.clipboard.len(), 2, "Copy takes both");
        h.step(&json!({"click": row(ids[1]), "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Delete 2 Selected Features"})).unwrap();
        h.settle();
        let left: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        assert_eq!(left, ids[2..], "Delete takes the same two");

        // A sketch and another feature selected: the sketch's Copy and Delete take both.
        let block = h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"body_name":"Block"})).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);
        h.step(&json!({"click": row(ids[2])})).unwrap();
        h.step(&json!({"click": row(block), "ctrl": true})).unwrap();
        h.step(&json!({"click": row(ids[2]), "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Copy"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.clipboard.len(), 2, "Copy takes the sketch and the box");
        h.step(&json!({"click": row(ids[2]), "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Delete 2 Selected Features"})).unwrap();
        h.settle();
        assert!(h.app.session.doc.features.is_empty(), "Delete takes the same two");
    }

    #[test]
    fn browser_feature_shift_click_selects_the_range_up_and_down() {
        let mut h = Harness::new();
        let ids: Vec<u64> = (0..5)
            .map(|i| {
                h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":format!("B{i}")})).unwrap()["feature"].as_u64().unwrap()
            })
            .collect();
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(2);
        let row = |id: u64| json!({"handle": format!("row:browser-feature:c0:{id}")});
        let all: Vec<Sel> = ids.iter().map(|&id| Sel::Feature { id }).collect();
        let sorted = |s: &[Sel]| {
            let mut v = s.to_vec();
            v.sort_by_key(|x| format!("{x:?}"));
            v
        };
        // Up: anchor on the last row, Shift+click the first.
        h.step(&json!({"click": row(ids[4])})).unwrap();
        h.frames(2);
        h.step(&json!({"click": row(ids[0]), "shift": true})).unwrap();
        h.frames(2);
        assert_eq!(sorted(&h.app.session.selection), sorted(&all), "Shift+click above the anchor");
        // Down: anchor on the first row, Shift+click the last.
        h.step(&json!({"click": row(ids[0])})).unwrap();
        h.frames(2);
        h.step(&json!({"click": row(ids[4]), "shift": true})).unwrap();
        h.frames(2);
        assert_eq!(sorted(&h.app.session.selection), sorted(&all), "Shift+click below the anchor");
    }

    /// #14850: Shift+click takes every row from the anchor to the row clicked, the rows scrolled
    /// out of view between them too, which are not built.
    #[test]
    fn browser_feature_shift_click_takes_the_rows_scrolled_out_of_view() {
        let mut h = Harness::new();
        let (ids, _) = planes(&mut h, 90);
        h.app.tree.expanded.insert("c0/features".into());
        h.settle();
        let row = |id: u64| json!({"handle": format!("row:browser-feature:c0:{id}")});
        let all: Vec<Sel> = ids.iter().map(|&id| Sel::Feature { id }).collect();
        let sorted = |s: &[Sel]| {
            let mut v = s.to_vec();
            v.sort_by_key(|x| format!("{x:?}"));
            v
        };
        let scroll = |h: &mut Harness, delta: f32| {
            let card = crate::scenario::rect_of("browser:card").unwrap();
            h.call("ui.scroll", json!({"x": card.center().x, "y": card.center().y, "delta": delta}));
            // A wheel's scroll eases in over several frames.
            h.settle();
            h.frames(60);
        };
        let (first, last) = (ids[0], ids[ids.len() - 1]);
        // Down: anchor on the first row, scroll to the end, Shift+click the last row.
        h.step(&json!({"click": row(first)})).unwrap();
        h.frames(2);
        scroll(&mut h, -5000.0);
        ROWS_WORKED.with(|n| n.set(0));
        h.frame();
        let worked = ROWS_WORKED.with(std::cell::Cell::get);
        assert!(worked < ids.len() / 2, "{worked} of {} feature rows built", ids.len());
        assert!(crate::scenario::handle_at(&format!("row:browser-feature:c0:{first}")).is_none(), "the anchor's row is not built");
        h.step(&json!({"click": row(last), "shift": true})).unwrap();
        h.frames(2);
        assert_eq!(sorted(&h.app.session.selection), sorted(&all), "Shift+click below the anchor, out of view");
        // Up: anchor on the last row, scroll back to the top, Shift+click the first row. Long
        // enough after the last click on that row that this one is not a double-click.
        h.frames(40);
        h.step(&json!({"click": row(last)})).unwrap();
        h.frames(2);
        scroll(&mut h, 5000.0);
        assert!(crate::scenario::handle_at(&format!("row:browser-feature:c0:{last}")).is_none(), "the anchor's row is not built");
        h.step(&json!({"click": row(first), "shift": true})).unwrap();
        h.frames(2);
        assert_eq!(sorted(&h.app.session.selection), sorted(&all), "Shift+click above the anchor, out of view");
    }

    #[test]
    fn browser_feature_hover_lights_what_its_timeline_item_lights() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        let round = h.app.run("solid.fillet", json!({"edges":[[0,0,10]],"radius":2,"name":"Round"})).unwrap()["feature"].as_u64().unwrap();
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(2);
        let row = crate::scenario::handle_at(&format!("row:browser-feature:c0:{round}")).unwrap();
        h.step(&json!({"move":[row.x,row.y]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(round));
        assert!(!h.app.session.has_selection(), "hovering doesn't select");
        h.step(&json!({"move":[5,5]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, None);
        // The timeline's own hover still lights it: the browser clears only what it set.
        let item = crate::scenario::handle_at("timeline:Round").unwrap();
        h.step(&json!({"move":[item.x,item.y]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(round));
        // With the timeline hidden, leaving the row still clears the browser's hover.
        h.app.ui.show_timeline = false;
        h.frames(2);
        let row = crate::scenario::handle_at(&format!("row:browser-feature:c0:{round}")).unwrap();
        h.step(&json!({"move":[row.x,row.y]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(round));
        h.step(&json!({"move":[5,5]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, None);
        // The timeline taking over the same feature the row lit (the pointer going straight from
        // one to the other) keeps it lit when the row's hover expires.
        h.step(&json!({"move":[row.x,row.y]})).unwrap();
        crate::semantic_content::set_timeline_feature_hover(&mut h.app, Some(round));
        h.step(&json!({"move":[5,5]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(round));
    }

    /// #14850: what a face picked in the view lights in the Features folders (its feature) is
    /// worked out once a frame, not again for every folder and every row: each time named every
    /// face of the picked body.
    #[test]
    fn a_picked_faces_feature_is_worked_out_once_a_frame() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        let base = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        planes(&mut h, 20);
        let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[30,0,0],"body_name":"Block"})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let placement = occurrence_key(&[part]);
        h.app.tree.expanded.extend(["c0/features".to_string(), format!("{placement}/features")]);
        h.app.tree.open_row(&placement);
        let state = h.app.session.world_state().unwrap();
        let faces = solidcraft_engine::doc::naming::face_names(state.body("Plate").unwrap());
        let index = faces.iter().position(|name| name.starts_with(&format!("F{base}:"))).unwrap();
        h.app.session.selection = vec![Sel::Face { body: "Plate".into(), index, point: cad_values::Vec3::ZERO }];
        h.frames(2);
        let passes = h.ctx.cumulative_pass_nr();
        FROM_VIEW_WORKED_OUT.with(|n| n.set(0));
        ROWS_WORKED.with(|n| n.set(0));
        h.frame();
        let passes = usize::try_from(h.ctx.cumulative_pass_nr() - passes).unwrap();
        let rows = ROWS_WORKED.with(std::cell::Cell::get);
        assert!(rows >= 10 * passes, "{rows} feature rows built in {passes} passes");
        assert_eq!(FROM_VIEW_WORKED_OUT.with(std::cell::Cell::get), passes, "once a frame, for {rows} feature rows");
        let mut lit = Lit::of(&mut h.app);
        assert_eq!(lit.features_from_view(&h.app), [None, Some(base)], "the picked face's feature");
    }

    fn find_in_timeline(app: &mut SolveApp, feature: u64, body: &str) {
        let state = app.session.world_state().unwrap();
        let model_body = state.body(body).unwrap();
        let names = solidcraft_engine::doc::naming::face_names(model_body);
        let index = names.iter().position(|name| name.starts_with(&format!("F{feature}:"))).unwrap();
        app.session.selection = vec![Sel::Face { body: body.into(), index, point: cad_values::Vec3::ZERO }];
        let item = crate::context_menu::items(app, &Target::Viewport).into_iter().find(|item| item.id == "ui.findTimeline").unwrap();
        assert!(item.enabled);
        crate::context_menu::run_item(app, &item, pos2(0.0, 0.0));
        assert_eq!(app.session.selection, [Sel::Feature { id: feature }]);
    }

    #[test]
    fn an_offset_plane_is_one_selection_in_the_features_the_history_and_the_view() {
        let mut h = Harness::new();
        let plane = h.app.run("construct.plane.offset", json!({"base":"XY","offset":31,"name":"Shelf"})).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);
        let doc = h.app.session.doc.clone();
        // A Features row or History icon picks the feature: the view lights the plane by name.
        assert_eq!(
            crate::viewport::displayed_selection(&h.app, &Sel::Feature { id: plane }),
            [Sel::Plane { name: "Shelf".into(), feature: Some(plane) }]
        );
        // The plane picked in the view (or the Construction row) is that same feature in the lists.
        assert_eq!(crate::timeline::feature_of_sel(&doc, &Sel::Plane { name: "Shelf".into(), feature: None }), Some(plane));
        h.app.session.selection = vec![Sel::Plane { name: "Shelf".into(), feature: None }];
        h.frames(2);
        assert_eq!(crate::timeline::feature_of_sel(&doc, &h.app.session.selection[0]), Some(plane));
        // The plane picked in the view is also what a drag, Copy or Delete from its row acts on.
        assert_eq!(crate::timeline::selected_feature_ids(&h.app), [plane]);
        assert_eq!(crate::timeline_left::drag_features(&mut h.app, plane, true), [plane]);
        // An origin plane is no feature, and an unknown name maps to nothing.
        assert_eq!(crate::timeline::feature_of_sel(&doc, &Sel::Plane { name: "XY".into(), feature: None }), None);
    }

    #[test]
    fn find_in_timeline_from_a_sketch_or_plane_row_leaves_the_browser_alone() {
        let mut h = Harness::new();
        let assembly = h.app.run("component.create", json!({"name":"Assembly"})).unwrap();
        h.app.run("component.create", json!({"name":"Part"})).unwrap();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XZ","name":"PartSketch"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[5,25],"p1":[15,32]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature("PartSketch").unwrap().id;
        let plane = h.app.run("construct.plane.offset", json!({"base":"XY","offset":30,"name":"PartPlane"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("occurrence.copy", json!({"occurrence":assembly["occurrence"],"translate":[90,0,0]})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.frames(2);
        let (collapsed, expanded) = (h.app.tree.collapsed.clone(), h.app.tree.expanded.clone());
        // Neither row says which copy it was in: revealing in "the first placement" picked the other copy.
        for (target, id) in [(Target::Sketch { id: sketch }, sketch), (Target::Plane { id: plane }, plane)] {
            let item = crate::context_menu::items(&h.app, &target).into_iter().find(|item| item.id == "ui.findTimeline").unwrap();
            crate::context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
            assert_eq!(h.app.session.selection, [Sel::Feature { id }]);
            assert!(h.app.tree.reveal_feature.is_none(), "{target:?}");
            assert_eq!((&h.app.tree.collapsed, &h.app.tree.expanded), (&collapsed, &expanded), "{target:?}");
        }
    }

    #[test]
    fn find_in_timeline_opens_the_picked_placements_features_folder_and_survives_reopen() {
        let mut h = Harness::new();
        let assembly = h.app.run("component.create", json!({"name":"Assembly"})).unwrap();
        let component = h.app.run("component.create", json!({"name":"Part"})).unwrap();
        let base = h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        let hole = h.app.run("solid.hole", json!({"position":[20,15,20],"diameter":8})).unwrap()["feature"].as_u64().unwrap();
        let fillet = h.app.run("solid.fillet", json!({"edges":[[0,0,10]],"radius":2})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("solid.hole", json!({"position":[32,20,20],"diameter":4})).unwrap();
        let copy = h.app.run("occurrence.copy", json!({"occurrence":assembly["occurrence"],"translate":[70,25,10]})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence":copy["occurrence"],"axis":[0,0,1],"angle":"35 deg","capture":true})).unwrap();
        let path = vec![copy["occurrence"].as_u64().unwrap(), component["occurrence"].as_u64().unwrap()];
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let world_body = h.app.session.occurrence_bodies(&path, false).unwrap()[0].clone();
        let saved = h.app.session.doc.to_json();
        h.app.session = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::from_json(&saved).unwrap());
        h.app.tree.collapsed.insert("c0".into());
        h.app.tree.collapsed.insert(occurrence_key(&path));
        use solidcraft_engine::panels::{InstanceId, LayoutAction, Mutation};
        let browser = InstanceId::new("browser").unwrap();
        let section = h.app.panel_runtime().unwrap().layout().layout().containing(&browser).unwrap().id.clone();
        h.app
            .dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![Mutation::Collapse { section, collapsed: true }] })
            .unwrap();
        let undo = h.app.session.undo.len();
        for id in [base, hole, fillet] {
            find_in_timeline(&mut h.app, id, &world_body);
            assert_eq!(h.app.tree.reveal_feature.as_ref().unwrap().path, path);
            assert!(!h.app.tree.collapsed.contains("c0"));
            assert!(!h.app.tree.collapsed.contains(&occurrence_key(&path)));
            assert!(!h.app.panel_runtime().unwrap().layout().layout().containing(&browser).unwrap().collapsed);
            h.frames(2);
            assert!(h.app.tree.reveal_feature.is_none(), "the actual feature row was drawn and scrolled to");
            let at = h.call("ui.at", json!({"handle":format!("row:browser-feature:{}:{id}",occurrence_key(&path))}));
            assert!(at["ok"].as_bool().unwrap_or(false), "{at}");
        }
        assert_eq!(h.app.session.doc.to_json(), saved);
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!(h.app.session.active_component, 0);
    }

    #[test]
    fn find_in_timeline_from_a_root_body_opens_the_root_features_folder() {
        let mut h = Harness::new();
        let base = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);
        assert!(
            h.call("ui.at", json!({"handle":format!("row:browser-feature:c0:{base}")}))["ok"].as_bool() != Some(true),
            "the folder starts closed"
        );
        let item =
            crate::context_menu::items(&h.app, &Target::Body { name: "Plate".into() }).into_iter().find(|item| item.id == "ui.findTimeline").unwrap();
        crate::context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
        assert!(h.app.tree.expanded.contains("c0/features"));
        h.frames(2);
        let at = h.call("ui.at", json!({"handle":format!("row:browser-feature:c0:{base}")}));
        assert!(at["ok"].as_bool().unwrap_or(false), "{at}");
        assert_eq!(h.app.session.selection, [Sel::Feature { id: base }]);
    }

    /// #14850: Find in Timeline scrolls a long Features folder to a feature far down it. Its row
    /// is not built until the rows scroll near it; until then the reveal scrolls to where it is.
    #[test]
    fn find_in_timeline_scrolls_to_a_feature_far_down_a_long_folder() {
        let mut h = Harness::new();
        let (ids, _) = planes(&mut h, 120);
        let base = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        let name = h.app.session.doc.feature(base).unwrap().name.clone();
        h.frames(2);
        find_in_timeline(&mut h.app, base, "Plate");
        ROWS_WORKED.with(|n| n.set(0));
        h.frame();
        let worked = ROWS_WORKED.with(std::cell::Cell::get);
        assert!(worked < ids.len() / 2, "{worked} of {} feature rows built", ids.len() + 1);
        assert!(h.app.tree.reveal_feature.is_some(), "the row is far below the view");
        let arrived = (0..240).any(|_| {
            h.frames(1);
            h.app.tree.reveal_feature.is_none()
        });
        assert!(arrived, "the far row was never scrolled to");
        h.frames(2);
        assert!(drawn_rows().iter().any(|(label, ..)| *label == name), "{:?}", drawn_rows());
        let at = h.call("ui.at", json!({"handle":format!("row:browser-feature:c0:{base}")}));
        assert!(at["ok"].as_bool().unwrap_or(false), "{at}");
        assert_eq!(h.app.session.selection, [Sel::Feature { id: base }]);
    }

    #[test]
    fn browser_find_from_a_body_or_its_face_reveals_the_body() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
        for pick in [Sel::Body { name: "Plate".into() }, Sel::Face { body: "Plate".into(), index: 0, point: cad_values::Vec3::ZERO }] {
            h.app.tree.reveal = None;
            h.app.session.selection = vec![pick.clone()];
            let item = crate::context_menu::items(&h.app, &Target::Viewport).into_iter().find(|item| item.id == "ui.findBrowser").unwrap();
            assert!(item.enabled, "{pick:?}");
            crate::context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
            assert_eq!(h.app.tree.reveal.as_deref(), Some("Plate"), "{pick:?}");
            assert_eq!(h.app.session.selection, [Sel::Body { name: "Plate".into() }], "{pick:?}");
        }
    }

    fn find_in_browser(app: &mut SolveApp, pick: Sel) {
        app.session.selection = vec![pick];
        let item = crate::context_menu::items(app, &Target::Viewport).into_iter().find(|item| item.id == "ui.findBrowser").unwrap();
        crate::context_menu::run_item(app, &item, pos2(0.0, 0.0));
    }

    fn face(body: &str) -> Sel {
        Sel::Face { body: body.into(), index: 0, point: cad_values::Vec3::ZERO }
    }

    fn browser_section_collapsed(app: &SolveApp) -> bool {
        use solidcraft_engine::panels::InstanceId;
        app.panel_runtime().unwrap().layout().layout().containing(&InstanceId::new("browser").unwrap()).unwrap().collapsed
    }

    fn set_browser_section_collapsed(app: &mut SolveApp, collapsed: bool) {
        use solidcraft_engine::panels::{InstanceId, LayoutAction, Mutation};
        let section = app.panel_runtime().unwrap().layout().layout().containing(&InstanceId::new("browser").unwrap()).unwrap().id.clone();
        app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![Mutation::Collapse { section, collapsed }] })
            .unwrap();
    }

    /// Find in Browser on a construction plane, axis or point (#15355): from the plane under the
    /// pointer, from a picked axis, or from the plane's own Find in Browser in the Timeline, the
    /// rows down to it in its component's Construction folder open (they start closed here) and
    /// its row is drawn, scrolled to and selected.
    #[test]
    fn browser_find_reveals_a_construction_plane_axis_or_point_in_its_component() {
        let mut h = Harness::new();
        assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": true}))["ok"], true);
        let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
        let plane = h.app.run("construct.plane.offset", json!({"base":"XY","offset":30,"name":"Datum"})).unwrap()["feature"].as_u64().unwrap();
        let axis = h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,0,10]},"name":"Spindle"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.ui.show_browser = true;
        let folder = format!("{}/construction", occurrence_key(&[part]));
        let finds: [(&str, Box<dyn Fn(&mut SolveApp)>); 4] = [
            (
                "Datum",
                Box::new(|app: &mut SolveApp| {
                    // A right-click on the plane: it stays unpicked, the menu knows it as `menu.plane`.
                    app.session.selection.clear();
                    app.menu.plane = Some("Datum".into());
                    let item = crate::context_menu::items(app, &Target::Viewport).into_iter().find(|item| item.id == "ui.findBrowser").unwrap();
                    app.menu.plane = None;
                    crate::context_menu::run_item(app, &item, pos2(0.0, 0.0));
                }),
            ),
            (
                "Spindle",
                Box::new(|app: &mut SolveApp| {
                    // A right-click on the axis leaves it unpicked too: the menu knows it as `menu.axis`.
                    app.session.selection.clear();
                    app.menu.axis = Some("Spindle".into());
                    let item = crate::context_menu::items(app, &Target::Viewport).into_iter().find(|item| item.id == "ui.findBrowser").unwrap();
                    app.menu.axis = None;
                    crate::context_menu::run_item(app, &item, pos2(0.0, 0.0));
                }),
            ),
            ("Spindle", Box::new(|app: &mut SolveApp| find_in_browser(app, Sel::Axis { name: "Spindle".into(), feature: None }))),
            ("Datum", Box::new(move |app: &mut SolveApp| crate::timeline::find_in_browser(app, &[plane]))),
        ];
        for (label, find) in finds {
            for key in [occurrence_key(&[part]), folder.clone()] {
                h.app.tree.open_row(&key);
                h.app.tree.collapsed.insert(key.clone());
                h.app.tree.expanded.remove(&key);
            }
            // A collapsed Browser section opens again too.
            set_browser_section_collapsed(&mut h.app, true);
            h.frames(2);
            assert!(!drawn_rows().iter().any(|(l, ..)| l == label), "{label} starts hidden");
            find(&mut h.app);
            assert!(!browser_section_collapsed(&h.app), "{label}");
            let id = if label == "Datum" { plane } else { axis };
            assert_eq!(h.app.tree.reveal_construction, Some(id), "{label}");
            h.frames(2);
            assert!(drawn_rows().iter().any(|(l, ..)| l == label), "{label}: {:?}", drawn_rows());
            assert!(h.app.tree.reveal_construction.is_none(), "{label}: the row was drawn and scrolled to");
            let sel = if label == "Datum" {
                Sel::Plane { name: label.into(), feature: Some(plane) }
            } else {
                Sel::Axis { name: label.into(), feature: Some(axis) }
            };
            assert_eq!(h.app.session.selection, [sel], "{label}");
        }
        // The origin planes are not construction features: nothing to find.
        h.app.session.selection.clear();
        h.app.menu.plane = Some("XY".into());
        assert!(!crate::context_menu::items(&h.app, &Target::Viewport).into_iter().any(|item| item.id == "ui.findBrowser"));
    }

    #[test]
    fn browser_find_opens_the_collapsed_rows_above_the_body() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
        let group = h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":["Plate"]})).unwrap()["group"].as_u64().unwrap();
        for key in ["c0".to_string(), "c0/bodies".to_string(), format!("c0/g{group}")] {
            h.app.tree.collapsed.insert(key);
        }
        h.frames(2);
        assert!(!drawn_rows().iter().any(|(label, ..)| label == "Plate"), "the body starts hidden");
        find_in_browser(&mut h.app, face("Plate"));
        h.frames(2);
        assert!(drawn_rows().iter().any(|(label, ..)| label == "Plate"), "{:?}", drawn_rows());
        assert!(h.app.tree.reveal.is_none(), "the body row was drawn and scrolled to");
        assert_eq!(h.app.session.selection, [Sel::Body { name: "Plate".into() }]);
    }

    #[test]
    fn browser_find_reveals_a_body_in_its_own_nested_placement() {
        let mut h = Harness::new();
        let assembly = h.app.run("component.create", json!({"name":"Assembly"})).unwrap();
        let component = h.app.run("component.create", json!({"name":"Part"})).unwrap();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
        let copy = h.app.run("occurrence.copy", json!({"occurrence":assembly["occurrence"],"translate":[70,25,10]})).unwrap();
        let first = vec![assembly["occurrence"].as_u64().unwrap(), component["occurrence"].as_u64().unwrap()];
        let later = vec![copy["occurrence"].as_u64().unwrap(), component["occurrence"].as_u64().unwrap()];
        h.app.run("component.activate", json!({"component":0})).unwrap();
        // The first placement's body keeps the definition's name, which every component's first
        // placement (the root's too) would also give; a later one has its own world name.
        for (path, named_plate) in [(first, true), (later, false)] {
            let world_body = h.app.session.occurrence_bodies(&path, false).unwrap()[0].clone();
            assert_eq!(world_body == "Plate", named_plate);
            h.app.tree.collapsed.insert("c0".into());
            for depth in 1..=path.len() {
                h.app.tree.collapsed.insert(occurrence_key(&path[..depth]));
            }
            h.app.tree.collapsed.insert(format!("{}/bodies", occurrence_key(&path)));
            find_in_browser(&mut h.app, face(&world_body));
            for depth in 1..=path.len() {
                assert!(!h.app.tree.collapsed.contains(&occurrence_key(&path[..depth])), "{world_body}: {:?}", &path[..depth]);
            }
            assert!(!h.app.tree.collapsed.contains(&format!("{}/bodies", occurrence_key(&path))), "{world_body}");
            h.frames(2);
            assert!(h.app.tree.reveal.is_none(), "{world_body}: the placed body row was drawn and scrolled to");
            assert_eq!(h.app.session.selection, [Sel::Body { name: world_body }]);
        }
    }

    /// #6083: in a long tree of placements, only the folded Features folders on screen work out
    /// their mark (each scanned the design's whole history, every frame); those on screen still
    /// show it. #14850: on a frame with the same model none looks through the history again; an
    /// error set in place still shows, as the marks read the results as they are.
    #[test]
    fn only_folded_features_folders_on_screen_work_out_their_mark() {
        let mut h = Harness::new();
        // The folders sit inside placements, which start closed (#9274).
        h.app.preferences.browser_components_open = true;
        let component = h.app.run("component.create", json!({"name":"Part"})).unwrap();
        let feature = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let first = component["occurrence"].as_u64().unwrap();
        for i in 1..=80 {
            h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[20.0 * f64::from(i),0,0]})).unwrap();
        }
        h.frames(2);
        let result = h.app.session.model.results.iter_mut().find(|r| r.id == feature).unwrap();
        result.error = Some("the blend is larger than the neighbouring faces".into());
        MARKS_WORKED_OUT.with(|n| n.set(0));
        model::PLACES_BUILT.with(|n| n.set(0));
        h.frame();
        let worked = MARKS_WORKED_OUT.with(std::cell::Cell::get);
        assert!(worked > 0 && worked < 40, "{worked} of 81 folded Features folders worked out their mark");
        assert_eq!(model::PLACES_BUILT.with(std::cell::Cell::get), 0, "the model is the same: the history is not looked through again");
        assert!(!crate::scenario::handles("status:error:Features").is_empty(), "a folder on screen shows its mark");
    }

    /// Whether a row is open, read the way it starts (the design's row open, the others as the
    /// preference says).
    fn row_open(app: &SolveApp, key: &str) -> bool {
        is_open(app, key, key == "c0" || rows_start_open(app))
    }

    /// While the Browser's rows start closed (Preferences › Layout, #8768), Find in Browser
    /// opens the rows down to the body it finds and no others, and lights them. The next find
    /// closes the rows the last one opened, but not rows opened or closed by hand since.
    #[test]
    fn browser_find_opens_only_the_found_bodys_rows_and_the_next_find_closes_them() {
        let mut h = Harness::new();
        assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": true}))["ok"], true);
        // Part placed twice, through two placements of Assembly, and Leaf inside Other.
        let assembly = h.app.run("component.create", json!({"name":"Assembly"})).unwrap()["occurrence"].as_u64().unwrap();
        let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
        let copy = h.app.run("occurrence.copy", json!({"occurrence":assembly,"translate":[70,25,10]})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let other = h.app.run("component.create", json!({"name":"Other"})).unwrap()["occurrence"].as_u64().unwrap();
        let leaf = h.app.run("component.create", json!({"name":"Leaf"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,90,0],"body_name":"Pin"})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.ui.show_browser = true;
        let (first, second, pin) = (vec![assembly, part], vec![copy, part], vec![other, leaf]);
        let mut rows = Vec::new();
        for path in [&first, &second, &pin] {
            rows.extend([occurrence_key(&path[..1]), occurrence_key(path), format!("{}/bodies", occurrence_key(path))]);
        }
        h.frames(2);
        assert!(rows.iter().all(|key| !row_open(&h.app, key)), "placements and folders start closed");
        let plate = h.app.session.occurrence_bodies(&second, false).unwrap()[0].clone();
        let first_plate = h.app.session.occurrence_bodies(&first, false).unwrap()[0].clone();
        find_in_browser(&mut h.app, face(&plate));
        let opened: Vec<&String> = rows.iter().filter(|key| row_open(&h.app, key)).collect();
        assert_eq!(opened, rows[3..6].iter().collect::<Vec<_>>(), "only the rows down to the body open");
        h.frames(2);
        assert!(h.app.tree.reveal.is_none(), "the body row was drawn and scrolled to");
        assert!(
            h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{plate}"))
                && !h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{first_plate}"))
        );
        h.app.viewport.hover = None;
        assert_eq!(Lit::of(&mut h.app).paths, std::slice::from_ref(&second), "the rows above the found body are marked");

        // By hand: the first Assembly opens, and Part in the second is closed and opened again.
        crate::test_support::click(&mut h, &format!("fold:occurrence:{assembly}"));
        let part_row = format!("fold:occurrence:{copy}/{part}");
        crate::test_support::click(&mut h, &part_row);
        crate::test_support::click(&mut h, &part_row);
        assert!(row_open(&h.app, &rows[0]) && row_open(&h.app, &rows[4]));

        let pin_body = h.app.session.occurrence_bodies(&pin, false).unwrap()[0].clone();
        find_in_browser(&mut h.app, face(&pin_body));
        let open: Vec<bool> = rows.iter().map(|key| row_open(&h.app, key)).collect();
        assert_eq!(
            open,
            [true, false, false, false, true, false, true, true, true],
            "the second Assembly and Part's Bodies close again; the rows opened by hand stay open: {rows:?}"
        );
        assert!(row_open(&h.app, "c0"));
        h.frames(2);
        assert!(
            h.app.tree.reveal.is_none()
                && h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.contains(&format!("b:{pin_body}"))
        );
        h.app.viewport.hover = None;
        assert_eq!(Lit::of(&mut h.app).paths, std::slice::from_ref(&pin));
        h.app.run("select.clear", json!({})).unwrap();
        assert!(Lit::of(&mut h.app).paths.is_empty(), "the marks go with the selection");
        assert!(!h.app.tree.found_rows.is_empty());
        // Another design's tab: a Find there leaves the rows of this one alone.
        crate::documents::new_tab(&mut h.app);
        assert!(h.app.tree.found_rows.is_empty() && h.app.tree.found.is_none(), "the rows found belong to the other design");
    }

    /// While the Browser's rows start closed, the History's Find in Browser finds the feature's
    /// body as the body's own Find in Browser does: the Browser shows, and only the rows down to
    /// the body open.
    #[test]
    fn history_find_in_browser_opens_the_rows_down_to_the_features_body() {
        let mut h = Harness::new();
        assert_eq!(h.call("ui.prefs", json!({"browser_rows_start_closed": true}))["ok"], true);
        let assembly = h.app.run("component.create", json!({"name":"Assembly"})).unwrap()["occurrence"].as_u64().unwrap();
        let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
        let feature = h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let path = [assembly, part];
        let rows = [occurrence_key(&path[..1]), occurrence_key(&path), format!("{}/bodies", occurrence_key(&path))];
        h.app.ui.show_browser = false;
        crate::timeline::find_in_browser(&mut h.app, &[feature]);
        assert!(h.app.ui.show_browser);
        assert!(rows.iter().all(|key| row_open(&h.app, key)), "{rows:?}");
        assert_eq!(h.app.session.selection, [Sel::Body { name: "Plate".into() }]);
        h.frames(2);
        assert!(h.app.tree.reveal.is_none(), "the body row was drawn and scrolled to");
    }

    /// With the default settings (rows start open), the History's Find in Browser also opens rows
    /// the user closed, as the 3D view's Find in Browser does (#30594).
    #[test]
    fn history_find_in_browser_opens_collapsed_rows_with_the_default_settings() {
        let mut h = Harness::new();
        assert!(!h.app.preferences.browser_rows_start_closed);
        let assembly = h.app.run("component.create", json!({"name":"Assembly"})).unwrap()["occurrence"].as_u64().unwrap();
        let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
        let feature = h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let path = [assembly, part];
        let rows = [occurrence_key(&path[..1]), occurrence_key(&path), format!("{}/bodies", occurrence_key(&path))];
        h.app.run("browser.collapse_all", json!({})).unwrap();
        h.frames(2);
        assert!(!row_open(&h.app, &rows[0]), "Collapse All closed the placement");
        crate::timeline::find_in_browser(&mut h.app, &[feature]);
        assert!(rows.iter().all(|key| row_open(&h.app, key)), "{rows:?}");
        assert_eq!(h.app.session.selection, [Sel::Body { name: "Plate".into() }]);
        h.frames(2);
        assert!(h.app.tree.reveal.is_none(), "the body row was drawn and scrolled to");
    }

    #[test]
    fn browser_find_reveals_a_placed_body_whose_row_is_off_screen() {
        let mut h = Harness::new();
        let component = h.app.run("component.create", json!({"name":"Part"})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let first = component["occurrence"].as_u64().unwrap();
        // Enough placements that the last one's row sits below the Browser's visible height.
        let mut last = first;
        for i in 1..=80 {
            last = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[20.0 * f64::from(i),0,0]})).unwrap()["occurrence"]
                .as_u64()
                .unwrap();
        }
        h.app.run("browser.collapse_all", json!({})).unwrap();
        h.frames(2);
        let world_body = h.app.session.occurrence_bodies(&[last], false).unwrap()[0].clone();
        // A later placement's body has its own world name; the row's label stays the local one.
        assert_ne!(world_body, "Plate");
        let plate_rows = || drawn_rows().into_iter().filter(|(label, ..)| label == "Plate").count();
        assert_eq!(plate_rows(), 0, "the body starts off screen and collapsed");
        find_in_browser(&mut h.app, face(&world_body));
        // The row is off screen, so the reveal only gives it a rect to scroll to; the scroll then
        // animates over several frames until the row is on screen and drawn.
        let arrived = (0..240).any(|_| {
            h.frames(1);
            plate_rows() == 1
        });
        assert!(arrived, "the off-screen placed body row was never scrolled into view");
        assert_eq!(h.app.session.selection, [Sel::Body { name: world_body }]);
    }

    #[test]
    fn browser_feature_imported_source_ids_never_reveal_an_unrelated_native_feature() {
        struct Source(std::path::PathBuf);
        impl Drop for Source {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let source = Source(std::env::temp_dir().join(format!("solidcraft-browser-import-{}-{stamp}.solidcraft", std::process::id())));
        let mut saved = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        saved.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Imported"})).unwrap();
        saved.run("file.save", json!({"path":source.0.to_string_lossy()})).unwrap();
        let mut h = Harness::new();
        let base = h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"body_name":"Native"})).unwrap()["feature"].as_u64().unwrap();
        let inserted = h.app.run("component.insert_design", json!({"path":source.0.to_string_lossy()})).unwrap();
        let path = vec![inserted["occurrence"].as_u64().unwrap()];
        let name = h.app.session.occurrence_bodies(&path, false).unwrap()[0].clone();
        let state = h.app.session.world_state().unwrap();
        let owner = state.body(&name).unwrap().feature;
        assert_ne!(owner, base);
        h.app.session.selection = vec![Sel::Face { body: name, index: 0, point: cad_values::Vec3::ZERO }];
        for id in ["ui.findTimeline", "ui.editFeature"] {
            let item = crate::context_menu::items(&h.app, &Target::Viewport).into_iter().find(|item| item.id == id).unwrap();
            assert!(!item.enabled || item.params.as_ref().unwrap()["feature"] == json!(owner), "{id}: {item:?}");
        }
    }

    /// #20405: a feature's sketch button and its Edit Profile Sketch entries say which sketch they
    /// open, so finding it takes no opening; the entries keep their label for scripts and keys.
    #[test]
    fn edit_profile_sketch_names_the_sketch_it_opens() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Lid outline"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let pad = h.app.run("solid.extrude", json!({"distance":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        let pad_name = h.app.session.doc.feature(pad).unwrap().name.clone();
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(2);
        let named = "Edit Profile Sketch: Lid outline";
        assert_eq!(crate::timeline::profile_sketch_tip(&h.app, sketch).as_deref(), Some(named));

        // The Browser button's tooltip.
        let button = crate::scenario::handle_at(&format!("action:{pad_name}")).unwrap();
        for _ in 0..40 {
            h.frame_with(vec![egui::Event::PointerMoved(button)]);
            if h.widget(named).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(h.widget(named).is_some(), "the sketch button's tooltip names the sketch");

        // The feature's right-click menu and the History menu: same label, the name on hover.
        let feature_menu = crate::context_menu::items(&h.app, &Target::Feature { id: pad });
        let history_menu = crate::timeline::feature_items(&h.app, pad);
        for (menu, items) in [("feature", feature_menu), ("history", history_menu)] {
            let edit = items.into_iter().find(|item| item.id == "ui.editSketch").unwrap_or_else(|| panic!("{menu}: no Edit Profile Sketch"));
            assert_eq!((edit.label.as_str(), edit.tip.as_deref(), edit.enabled), ("Edit Profile Sketch", Some(named), true), "{menu}");
        }
    }

    /// #20405: a sketch's menu lists the features built from it, read from their inputs; picking one
    /// selects it. A sketch nothing is built from has the entry off, saying so.
    #[test]
    fn a_sketch_menu_lists_the_features_that_use_it() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Lid outline"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let plate = h.app.run("solid.extrude", json!({"sketch": sketch, "distance":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        let spare = h.app.run("sketch.create", json!({"plane":"XZ","name":"Spare"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.circle.center", json!({"center":[40,5],"radius":3})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let lid = h.app.run("solid.extrude", json!({"sketch": sketch, "distance":2,"body_name":"Lid"})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(crate::timeline::sketch_users(&h.app, sketch), vec![plate, lid]);

        let used_by = |app: &SolveApp, id: u64| {
            crate::context_menu::items(app, &Target::Sketch { id })
                .into_iter()
                .find(|item| item.id == "ui.sketchUsedBy")
                .expect("Used by in the sketch menu")
        };
        let item = used_by(&h.app, sketch);
        assert!(item.enabled);
        let names: Vec<String> = [plate, lid].iter().map(|id| crate::i18n::tr_name(&h.app.session.doc.feature(*id).unwrap().name)).collect();
        assert_eq!(item.children.iter().map(|child| child.label.clone()).collect::<Vec<_>>(), names);

        let none = used_by(&h.app, spare);
        assert!(!none.enabled && none.children.is_empty());
        assert_eq!(none.tip.as_deref(), Some(h.app.tr_by_id("browser.sketch_used_by_none")));

        crate::context_menu::run_item(&mut h.app, &item.children[1], egui::pos2(0.0, 0.0));
        assert_eq!(h.app.session.selection, vec![Sel::Feature { id: lid }], "picking a user selects it");
    }

    /// A feature's browser row has the timeline's actions: its sketch button and menu edit the
    /// profile sketch, and the menu suppresses and rolls back; rolled-back rows stay listed.
    #[test]
    fn coil_and_revolve_share_the_browser_profile_sketch_reference() {
        for history in [false, true] {
            for command in ["solid.revolve", "solid.coil"] {
                let mut h = Harness::new();
                let sketch = h.app.run("sketch.create", json!({"plane":"XZ","name":"Section"})).unwrap()["sketch"].as_u64().unwrap();
                h.app.run("sketch.rectangle.two_point", json!({"p0":[10,-0.5],"p1":[11,0.5]})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
                let params = if command == "solid.coil" {
                    json!({"sketch":sketch,"axis":"Z","pitch":8,"revolutions":1,"name":"Turn"})
                } else {
                    json!({"sketch":sketch,"axis":"Z","angle":90,"name":"Turn"})
                };
                let feature = h.app.run(command, params).unwrap()["feature"].as_u64().unwrap();
                h.app.tree.expanded.insert("c0/features".into());
                if history {
                    h.app.preferences.history_sketches = crate::prefs::HistorySketches::UnderFeature;
                    h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
                }
                h.frames(4);
                for target in [Target::Feature { id: feature }, Target::Timeline { feature }] {
                    let items = crate::context_menu::items(&h.app, &target);
                    let edit = items.iter().find(|item| item.id == "ui.editSketch").unwrap();
                    assert!(edit.enabled, "{command}, history={history}");
                    assert_eq!(edit.params.as_ref().unwrap()["sketch"], json!(sketch));
                }
                if history {
                    assert_eq!(fold_of("Turn"), Some(false));
                    h.step(&json!({"click":{"handle":"fold:Turn"}})).unwrap();
                    h.frames(2);
                    assert_eq!(count("Section"), 1, "the source sketch is listed under {command}");
                }
                h.step(&json!({"click":{"handle":"action:Turn"}})).unwrap();
                h.frames(2);
                assert_eq!(h.app.session.active_sketch, Some(sketch), "{command}, history={history}");
            }
        }
    }

    #[test]
    fn a_primitive_coil_has_no_profile_sketch_reference() {
        let mut h = Harness::new();
        let feature = h.app.run("solid.coil", json!({"diameter":20,"section_size":1,"pitch":8,"revolutions":1,"name":"Spring"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(3);
        assert!(crate::scenario::handle_at("action:Spring").is_none());
        let menu = crate::context_menu::items(&h.app, &Target::Feature { id: feature });
        assert!(!menu.iter().find(|item| item.id == "ui.editSketch").unwrap().enabled);
        let timeline = crate::timeline::feature_items(&h.app, feature);
        assert!(timeline.iter().all(|item| item.id != "ui.editSketch"));
    }

    /// #43037: a Hole at sketch points has the sketch button and the menu entries of an Extrude, a
    /// Single hole on one point too; a Hole at a position has none.
    #[test]
    fn a_hole_at_sketch_points_links_to_its_sketch() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 10})).unwrap();
        let plane = json!({"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let sketch = h.app.run("sketch.create", json!({"plane": plane, "name": "Spots"})).unwrap()["sketch"].as_u64().unwrap();
        for (id, x) in [("a", 10), ("b", 25), ("c", 40)] {
            h.app.run("sketch.point", json!({"point": [x, 10], "id": id})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        let mut hole = |params| h.app.run("solid.hole", params).unwrap()["feature"].as_u64().unwrap();
        let several = hole(json!({"sketch": "Spots", "points": ["a", "b"], "diameter": 4, "name": "Several"}));
        let single = hole(json!({"sketch": "Spots", "points": ["c"], "single": true, "diameter": 4, "depth": 3, "name": "Single"}));
        let loose = hole(json!({"position": [52, 10, 10], "diameter": 4, "name": "Loose"}));
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(3);

        for (name, feature) in [("Several", several), ("Single", single)] {
            assert!(crate::scenario::handle_at(&format!("action:{name}")).is_some(), "{name} has the sketch button");
            for target in [Target::Feature { id: feature }, Target::Timeline { feature }] {
                let items = crate::context_menu::items(&h.app, &target);
                let edit = items.iter().find(|item| item.id == "ui.editSketch").unwrap_or_else(|| panic!("{name}: no sketch entry"));
                assert!(edit.enabled, "{name}");
                assert_eq!(edit.tip.as_deref(), Some("Edit Profile Sketch: Spots"), "{name}");
                assert_eq!(edit.params, Some(json!({"sketch": sketch})), "{name}");
            }
        }
        assert!(crate::scenario::handle_at("action:Loose").is_none());
        let menu = crate::context_menu::items(&h.app, &Target::Feature { id: loose });
        assert!(!menu.iter().find(|item| item.id == "ui.editSketch").unwrap().enabled);
        assert!(crate::timeline::feature_items(&h.app, loose).iter().all(|item| item.id != "ui.editSketch"));

        h.step(&json!({"click": {"handle": "action:Several"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.active_sketch, Some(sketch), "the button opens the points' sketch");
    }

    #[test]
    fn browser_feature_row_edits_its_sketch_suppresses_and_rolls_back() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let pad = h.app.run("solid.extrude", json!({"distance":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        let block = h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"body_name":"Block"})).unwrap()["feature"].as_u64().unwrap();
        let (pad_name, block_name) = (h.app.session.doc.feature(pad).unwrap().name.clone(), h.app.session.doc.feature(block).unwrap().name.clone());
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(2);
        // Only a feature with a profile sketch gets the button.
        assert!(crate::scenario::handle_at(&format!("action:{block_name}")).is_none());
        // The button sits right after the name, not at the far edge of a wide browser.
        let name = crate::scenario::rect_of(&format!("row_label:{pad_name}")).unwrap();
        let button = crate::scenario::handle_at(&format!("action:{pad_name}")).unwrap();
        assert!(button.x > name.right() && button.x < name.right() + 20.0, "{name:?} {button:?}");
        h.step(&json!({"click": {"handle": format!("action:{pad_name}")}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.active_sketch, Some(sketch), "the button opens the profile sketch");
        h.app.finish_sketch();
        h.frames(2);

        let menu = |h: &Harness, id: u64| crate::context_menu::items(&h.app, &Target::Feature { id });
        let edit = menu(&h, pad).into_iter().find(|item| item.id == "ui.editSketch").unwrap();
        assert!(edit.enabled && edit.params.as_ref().unwrap()["sketch"] == json!(sketch), "{edit:?}");
        assert!(!menu(&h, block).into_iter().find(|item| item.id == "ui.editSketch").unwrap().enabled);
        let run = |h: &mut Harness, id: u64, command: &str| {
            let item = menu(h, id).into_iter().find(|item| item.id == command).unwrap();
            crate::context_menu::run_item(&mut h.app, &item, Pos2::ZERO);
            for _ in 0..500 {
                if h.app.deferred.is_none() && h.app.deferred_queue.is_empty() {
                    break;
                }
                h.frame();
            }
            h.frames(2);
        };
        run(&mut h, block, "timeline.suppress");
        assert!(h.app.session.doc.feature(block).unwrap().suppressed);
        run(&mut h, block, "timeline.suppress");
        assert!(!h.app.session.doc.feature(block).unwrap().suppressed, "the second click unsuppresses");
        run(&mut h, pad, "timeline.roll_to");
        let pad_index = h.app.session.doc.feature_index(pad).unwrap();
        assert_eq!(h.app.session.doc.marker, Some(pad_index + 1), "the marker goes right after the feature");
        let labels: Vec<_> = drawn_rows().into_iter().map(|(label, ..)| label).collect();
        assert!(labels.contains(&block_name), "a rolled-back feature stays listed: {labels:?}");
    }

    /// #12720: a feature inside a placed component, double-clicked in its Features folder, is
    /// edited with its component active, in its placement; OK and Cancel make the component active
    /// before the double-click active again, as Finish Sketch does for a sketch row (#8127). A
    /// component activated while the editor is open stays active, and a feature of the design
    /// itself activates nothing.
    #[test]
    fn a_feature_edited_from_a_placed_components_folder_gives_the_active_component_back() {
        let mut h = Harness::new();
        let plate = h.app.run("solid.box", json!({"length":60,"width":40,"height":8,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        let bracket = h.app.run("component.create", json!({"name":"Bracket","grounded":false})).unwrap();
        let pad = h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"body_name":"Block"})).unwrap()["feature"].as_u64().unwrap();
        let comp = bracket["component"].as_u64().unwrap();
        let path = vec![bracket["occurrence"].as_u64().unwrap()];
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence":path[0],"translate":[0,0,8]})).unwrap();
        // Find in Timeline opens the placement's rows down to the feature (and the root's folder).
        let block = h.app.session.occurrence_bodies(&path, false).unwrap()[0].clone();
        reveal(&mut h.app, pad, &block);
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(2);
        let row = json!({"handle": format!("row:browser-feature:{}:{pad}", occurrence_key(&path))});
        let closed = |h: &mut Harness| {
            for _ in 0..500 {
                if h.app.dialog.is_none() && h.app.applying.is_none() && h.app.deferred.is_none() && h.app.deferred_queue.is_empty() {
                    break;
                }
                h.frame();
            }
            assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            // Long enough that the next click is not a double or triple click.
            h.frames(40);
        };
        let active = |h: &Harness| (h.app.session.active_component, h.app.session.active_occurrence_path.clone());
        for close in ["dialog:OK", "dialog:Cancel"] {
            h.step(&json!({"click": row, "double": true})).unwrap();
            h.frames(2);
            assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some_and(|(id, _)| id == pad)), "{close}: the editor opened");
            assert_eq!(active(&h), (comp, Some(path.clone())), "{close}: the bracket is active while its feature is edited");
            h.step(&json!({"click": {"handle": close}})).unwrap();
            closed(&mut h);
            assert_eq!(active(&h), (0, None), "{close}: the design is active again");
        }
        // Another command taking over ends the editor the same way.
        h.step(&json!({"click": row, "double": true})).unwrap();
        h.frames(2);
        assert_eq!(active(&h).0, comp);
        h.step(&json!({"start": "solid.box"})).unwrap();
        h.frames(2);
        assert_eq!(active(&h), (0, None), "the design is active again once another command took over");
        crate::dialogs::cancel(&mut h.app);
        h.frames(40);
        // A component activated while the editor is open stays active.
        let other = h.app.run("component.create", json!({"name":"Other"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.frames(2);
        h.step(&json!({"click": row, "double": true})).unwrap();
        h.frames(2);
        h.app.run("component.activate", json!({"component":other})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        closed(&mut h);
        assert_eq!(active(&h).0, other, "the component activated meanwhile stays active");
        // The bracket already active: editing its feature leaves it active.
        h.app.run("component.activate", json!({"component":comp,"occurrence":path[0],"path":path})).unwrap();
        h.frames(2);
        h.step(&json!({"click": row, "double": true})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        closed(&mut h);
        assert_eq!(active(&h), (comp, Some(path.clone())), "a component active already stays active");
        // A feature of the design itself, edited from the root Features folder, activates nothing.
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": format!("row:browser-feature:c0:{plate}")}, "double": true})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some_and(|(id, _)| id == plate)));
        assert!(h.app.pre_edit_component.is_none());
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        closed(&mut h);
        assert_eq!(active(&h), (0, None));
    }

    /// #10079: three extrusions of one visible sketch, the first renamed. A click just past the end
    /// of a feature's name, or a press on the name that slips a few points before its release,
    /// selects the feature; only the sketch button itself opens the sketch.
    #[test]
    fn clicking_just_past_a_feature_name_selects_it_without_opening_its_sketch() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Sketch1"})).unwrap()["sketch"].as_u64().unwrap();
        for (p0, p1) in [([0, 0], [10, 10]), ([20, 0], [30, 10]), ([40, 0], [50, 10])] {
            h.app.run("sketch.rectangle.two_point", json!({"p0":p0,"p1":p1})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        let mut ids = Vec::new();
        for profile in 0..3 {
            let made = h.app.run("solid.extrude", json!({"sketch":sketch,"profiles":[profile],"distance":5})).unwrap();
            ids.push(made["feature"].as_u64().unwrap());
            if profile == 0 {
                h.app.run("timeline.rename", json!({"feature":ids[0],"name":"Lid"})).unwrap();
            }
        }
        // The sketch stays shown, as in the report.
        crate::browser::set_sketch_visible(&mut h.app, sketch, true);
        h.app.tree.expanded.insert("c0/features".into());
        h.settle();
        assert!(crate::browser::sketch_visible(&h.app, sketch));
        let press = |h: &mut Harness, at: Pos2, pressed: bool| {
            h.frame_with(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        };
        // A press at `from` released at `to`, then long enough that the next click is not a double.
        let click = |h: &mut Harness, from: Pos2, to: Pos2| {
            h.frame_with(vec![egui::Event::PointerMoved(from)]);
            press(h, from, true);
            h.frame_with(vec![egui::Event::PointerMoved(to)]);
            press(h, to, false);
            h.frames(30);
        };
        for (round, id) in ids.iter().chain(&ids).enumerate() {
            let name = h.app.session.doc.feature(*id).unwrap().name.clone();
            for (from, to) in [(1.0, 1.0), (5.0, 5.0), (-2.0, 4.0)] {
                // Selected rows draw their name in semibold, wider: measure it each time.
                let label = crate::scenario::rect_of(&format!("row_label:{name}")).unwrap();
                let at = |dx: f32| pos2(label.right() + dx, label.center().y);
                click(&mut h, at(from), at(to));
                assert_eq!(h.app.session.active_sketch, None, "round {round}: {name} clicked {from}..{to} points past its name opened the sketch");
                assert!(h.app.dialog.is_none(), "round {round}: {name} opened a dialog");
                assert_eq!(h.app.session.selection, [Sel::Feature { id: *id }], "round {round}: {name} {from}..{to}");
            }
        }
        h.step(&json!({"click": {"handle": "action:Extrude1"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.active_sketch, Some(sketch), "the sketch button still opens the sketch");
    }

    fn settle_heavy(h: &mut Harness) {
        for _ in 0..500 {
            if h.app.deferred.is_none() && h.app.deferred_queue.is_empty() {
                break;
            }
            h.frame();
        }
        h.frames(2);
    }

    fn count(label: &str) -> usize {
        drawn_rows().iter().filter(|(l, ..)| l == label).count()
    }

    fn fold_of(label: &str) -> Option<bool> {
        drawn_rows().into_iter().find(|(l, ..)| l == label).and_then(|(.., open)| open)
    }

    /// With `sketch_state_marks` on, an under constrained sketch's row reads `(-) Name` in the
    /// browser's history and in its Sketches folder, as the History's chip does; its handles,
    /// search and rename keep the name. A fully constrained sketch keeps its name alone.
    #[test]
    fn sketch_state_marks_go_before_under_constrained_sketch_names() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Loose"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance":10,"name":"Pad","body_name":"Plate"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XZ","name":"Empty"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.app.preferences.history_sketches = crate::prefs::HistorySketches::UnderFeature;
        h.frames(3);
        h.step(&json!({"click": {"handle": "fold:Pad"}})).unwrap();
        h.frames(2);
        assert_eq!(count("Loose"), 1, "marks off: the name alone");
        assert_eq!(count("(-) Loose"), 0);

        assert!(h.call("ui.prefs", json!({"sketch_state_marks": true}))["error"].is_null());
        h.frames(3);
        assert_eq!(count("(-) Loose"), 1, "under constrained: (-) before the name");
        assert_eq!(count("Loose"), 0);
        assert_eq!(count("Empty"), 1, "nothing drawn: no mark");
        assert!(crate::scenario::handle_at("row:Loose").is_some(), "the row's handle keeps the name");
        let doc = &h.app.session.doc;
        let state = h
            .app
            .session
            .model
            .state()
            .sketches
            .iter()
            .find(|ss| doc.feature(ss.feature).is_some_and(|f| f.name == "Loose"))
            .map(|ss| crate::sketch_state::SketchState::of(ss));
        assert!(matches!(state, Some(crate::sketch_state::SketchState::Under(_))), "{state:?}");
        assert_eq!(crate::sketch_state::SketchState::Full.mark(), None);
        assert_eq!(crate::sketch_state::SketchState::Conflict.mark(), Some("(+)"));
        assert_eq!(crate::sketch_state::SketchState::marked(state, false, "Loose"), None, "off: no mark");

        h.app.preferences.sketch_state_icons = false;
        h.frames(2);
        assert_eq!(count("(-) Loose"), 1, "the marks don't need the state icons");
    }

    /// History in the browser: no timeline; with Sketches: Under their feature a sketch sits
    /// under its extrusion, folded; dragging the marker above that extrusion rolls both back with
    /// the timeline's command.
    #[test]
    fn browser_history_mode_nests_a_sketch_under_its_feature_and_drags_the_marker() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let pad = h.app.run("solid.extrude", json!({"distance":10,"name":"Pad","body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"name":"Block","body_name":"Block"})).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        assert!(h.app.preferences.history_in_browser && !h.app.preferences.timeline_left);
        h.frames(3);
        assert!(h.app.shell.history.is_none(), "no timeline beside the browser history");
        assert_eq!(count("Profile"), 1, "the Sketches folder starts closed: only the sketch's history row");
        assert_eq!(fold_of("Pad"), None, "in creation order nothing is listed under the extrusion");

        h.app.preferences.history_sketches = crate::prefs::HistorySketches::UnderFeature;
        h.frames(2);
        assert_eq!(fold_of("Pad"), Some(false), "the extrusion folds over its sketch");
        assert_eq!(count("Profile"), 0, "folded: the sketch is not a row of its own");
        h.step(&json!({"click": {"handle": "fold:Pad"}})).unwrap();
        h.frames(2);
        assert_eq!(count("Profile"), 1, "unfolded: the sketch is under the extrusion");
        assert!(h.app.tree.expanded.contains(&crate::timeline_left::sketches_key(pad)), "the same fold as the vertical History");
        let rows = drawn_rows();
        let (sketch_row, pad_row) = (rows.iter().find(|(l, ..)| l == "Profile").unwrap().1, rows.iter().find(|(l, ..)| l == "Pad").unwrap().1);
        assert!(sketch_row.top() > pad_row.top(), "the sketch is below its feature");

        let row = crate::scenario::handle_at(&format!("row:browser-feature:c0:{pad}")).unwrap();
        h.step(&json!({"drag":[{"handle":"browser:rollback"},[row.x, row.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        let sketch_index = h.app.session.doc.feature_index(sketch).unwrap();
        assert_eq!(h.app.session.doc.marker, Some(sketch_index), "dropped above the extrusion: it and its sketch are rolled back");
        assert_eq!(fold_of("Pad"), Some(true), "rolled back together, the sketch stays under it");

        h.app.run("view.history_layout", json!({"dock":"bottom"})).unwrap();
        assert!(!h.app.preferences.history_in_browser);
    }

    /// The option is a ticked or unticked row in the View section of the Browser panel's ⋯ menu,
    /// and a click on the row turns the saved setting over.
    #[test]
    fn the_history_without_a_folder_option_is_a_row_of_the_browser_menu() {
        let mut h = Harness::new();
        assert!(!h.app.preferences.browser_history_without_folder, "off by default");
        assert!(
            crate::browser::menu_toggles(&h.app).contains(&("history-without-folder", "prefs.browser_history_without_folder", false)),
            "a row of the menu, unticked"
        );
        crate::browser::menu_action(&mut h.app, "history-without-folder").unwrap();
        assert!(h.app.preferences.browser_history_without_folder, "a click turns it on");
        assert!(crate::browser::menu_toggles(&h.app).contains(&("history-without-folder", "prefs.browser_history_without_folder", true)), "ticked");
        crate::browser::menu_action(&mut h.app, "history-without-folder").unwrap();
        assert!(!h.app.preferences.browser_history_without_folder, "a second click turns it off");
    }

    /// "History without a folder": the features are listed straight under the component, one
    /// level up, with no History folder row; off, they sit in the folder.
    #[test]
    fn browser_history_without_folder_lists_features_under_the_component() {
        let mut h = Harness::new();
        // The body has its own name, so "Block" is only the feature's row.
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"name":"Block","body_name":"Cube"})).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.frames(3);
        let history = tr!("ui.history_title").to_string();
        let indent = |label: &str| crate::scenario::handle_at(&format!("indent:{label}")).unwrap_or_else(|| panic!("indent:{label}")).x;
        assert_eq!(count(&history), 1, "off by default: the History folder");
        let (in_folder, origin) = (indent("Block"), indent("Origin"));
        assert!(in_folder > origin + 1.0, "in the folder, the feature is one level in");

        h.app.preferences.browser_history_without_folder = true;
        h.frames(2);
        assert_eq!(count(&history), 0, "no History folder row");
        assert_eq!(count("Block"), 1, "the feature is still listed");
        assert!((indent("Block") - origin).abs() < 0.5, "at the component's folders' level");
    }

    /// The browser lists sketches as the vertical History does (`history_rows`): a shared sketch
    /// under its first feature, an unused one and one the marker separates from its feature as
    /// rows of their own; selecting a feature lights its sketch.
    #[test]
    fn browser_history_mode_lists_sketches_like_the_vertical_history() {
        let mut h = Harness::new();
        let two = h.app.run("sketch.create", json!({"plane":"XY","name":"Two"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[20,0],"p1":[30,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch":"Two","profiles":[0],"distance":5,"name":"Low","body_name":"A"})).unwrap();
        let high = h.app.run("solid.extrude", json!({"sketch":"Two","profiles":[1],"distance":15,"name":"High","body_name":"B"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        let post = h.app.run("sketch.create", json!({"plane":"XY","name":"PostSketch"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.circle.center", json!({"center":[50,5],"radius":3})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance":8,"name":"Post","body_name":"C"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XZ","name":"Unused"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":3})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.preferences.history_sketches = crate::prefs::HistorySketches::UnderFeature;
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.frames(3);
        assert_eq!(fold_of("Low"), Some(false), "a shared sketch is listed under its first feature");
        assert_eq!(fold_of("High"), None, "no reference rows in the browser");
        assert_eq!(count("Unused"), 1, "an unused sketch is its own row");
        assert_eq!(fold_of("Post"), Some(false), "the post's own sketch is under it");

        // Selecting a feature lights the row of the sketch it is built from.
        h.app.run("select.set", json!({"items":[{"type":"feature","id":high}]})).unwrap();
        h.frames(2);
        assert!(lit_by_selection(&h.app).contains(&two));

        // The marker between the post's sketch and the post: the sketch is built, the post is
        // not, so the sketch shows on its own above the marker.
        let index = h.app.session.doc.feature_index(post).unwrap();
        h.app.run("timeline.roll_to", json!({"position": index + 1})).unwrap();
        h.frames(2);
        assert_eq!(fold_of("Post"), None, "split by the marker: nothing under the post");
        assert_eq!(count("PostSketch"), 1, "the sketch is its own row");
    }

    /// A sketch row in the browser's history has the eye its Sketches folder row has.
    #[test]
    fn browser_history_sketch_rows_have_an_eye() {
        let mut h = Harness::new();
        h.app.preferences.history_sketches = crate::prefs::HistorySketches::UnderFeature;
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        let two = h.app.run("sketch.create", json!({"plane":"XY","name":"Two"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch":"Two","profiles":[0],"distance":5,"name":"Low","body_name":"A"})).unwrap();
        let shown = |h: &Harness| solidcraft_engine::view::sketch_shown(&h.app.session, two);
        h.frames(2);
        assert!(!shown(&h), "a used sketch is hidden");
        h.step(&json!({"click": {"handle": "fold:Low"}})).unwrap();
        h.frames(2);
        let row = crate::scenario::handle_at(&format!("row:browser-feature:c0:{two}")).unwrap();
        let eye = crate::scenario::handle_at("eye:Two").unwrap();
        assert!((eye.y - row.y).abs() < 2.0, "the eye is on the sketch's history row");
        h.step(&json!({"click": {"handle": "eye:Two"}})).unwrap();
        h.frames(2);
        assert!(shown(&h), "its eye shows it");
        h.step(&json!({"click": {"handle": "eye:Two"}})).unwrap();
        h.frames(2);
        assert!(!shown(&h), "and hides it again");
    }

    /// #8592: a feature that failed has an error mark in the browser's history, one that built
    /// with a warning a warning mark, and the others none; the folded History carries the worst
    /// of its features, and a suppressed feature none.
    #[test]
    fn browser_history_marks_errors_and_warnings_and_the_folded_history_takes_the_worst() {
        let mut h = Harness::new();
        let mut boxes = Vec::new();
        for (i, name) in ["Clean", "Broken", "Warned"].into_iter().enumerate() {
            let size = 5 + i as u64;
            let r = h.app.run("solid.box", json!({"length":size,"width":size,"height":size,"name":name,"body_name":name})).unwrap();
            boxes.push(r["feature"].as_u64().unwrap());
        }
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        settle_heavy(&mut h);
        let set = |h: &mut Harness| {
            for (id, error, warning) in [
                (boxes[1], Some("the blend is larger than the neighbouring faces"), None),
                (boxes[2], None, Some("edge 3 no longer exists; using the edge at the picked point")),
            ] {
                let result = h.app.session.model.results.iter_mut().find(|r| r.id == id).unwrap();
                result.error = error.map(str::to_string);
                result.warning = warning.map(str::to_string);
            }
        };
        set(&mut h);
        h.frames(2);
        let marks = || {
            let mut marks: Vec<String> = crate::scenario::handles("status:").into_iter().map(|(name, _)| name).collect();
            marks.sort();
            marks.dedup();
            marks
        };
        assert_eq!(marks(), ["status:error:Broken", "status:warning:Warned"]);

        h.app.tree.collapsed.insert("c0/history".into());
        h.frames(2);
        assert_eq!(marks(), ["status:error:History"], "the folded History shows its worst feature's mark");

        h.app.tree.collapsed.remove("c0/history");
        h.app.run("timeline.suppress", json!({"feature":boxes[1],"suppressed":true})).unwrap();
        settle_heavy(&mut h);
        set(&mut h);
        h.frames(2);
        assert_eq!(marks(), ["status:warning:Warned"], "a suppressed feature isn't built and has no mark");
    }

    /// #9565: with the History in the browser, dragging a feature row moves the feature as the
    /// History at the left does, and the marker still drags on its own.
    #[test]
    fn browser_history_rows_reorder_by_drag_and_the_marker_still_rolls_back() {
        let mut h = Harness::new();
        let mut ids = Vec::new();
        for (i, name) in ["First", "Second", "Third"].into_iter().enumerate() {
            let size = 5 + i as u64;
            let r = h.app.run("solid.box", json!({"length":size,"width":size,"height":size,"name":name,"body_name":name})).unwrap();
            ids.push(r["feature"].as_u64().unwrap());
        }
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        settle_heavy(&mut h);
        let order = |h: &Harness| h.app.session.doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
        assert_eq!(order(&h), ids);

        let first = crate::scenario::handle_at(&format!("row:browser-feature:c0:{}", ids[0])).unwrap();
        h.step(&json!({"drag":[{"handle":format!("row:browser-feature:c0:{}", ids[2])},[first.x, first.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(order(&h), [ids[2], ids[0], ids[1]], "dropped above the first row: the third feature moves to the top");
        assert_eq!(h.app.session.doc.marker, None, "dropped above the marker: still built");

        let second = crate::scenario::handle_at(&format!("row:browser-feature:c0:{}", ids[1])).unwrap();
        h.step(&json!({"drag":[{"handle":"browser:rollback"},[second.x, second.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(h.app.session.doc.marker, Some(2), "the marker drag still rolls back");
        assert_eq!(order(&h), [ids[2], ids[0], ids[1]], "rolling back moves no feature");
    }

    /// With the History in the browser, only the active component's History shows the marker:
    /// one in every placed component's folder cluttered the tree.
    #[test]
    fn browser_history_marker_shows_only_in_the_active_component() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":30,"width":30,"height":5,"body_name":"Plate"})).unwrap();
        let bracket = h.app.run("component.create", json!({"name":"Bracket","grounded":false})).unwrap();
        let comp = bracket["component"].as_u64().unwrap();
        let path = vec![bracket["occurrence"].as_u64().unwrap()];
        let block = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        settle_heavy(&mut h);
        // Both History folders open, the placement's too.
        let scope = occurrence_key(&path);
        for key in [scope.clone(), format!("{scope}/history"), "c0/history".into()] {
            set_open(&mut h.app, &key, true, true);
        }
        // The markers drawn in one frame: the one that drags, and faint ones.
        let drawn = |h: &mut Harness| {
            h.frames(2);
            MARKERS_DRAWN.with(|n| n.set(0));
            FAINT_MARKERS_DRAWN.with(|n| n.set(0));
            h.frame();
            (MARKERS_DRAWN.with(std::cell::Cell::get), FAINT_MARKERS_DRAWN.with(std::cell::Cell::get))
        };
        assert_eq!(drawn(&mut h), (1, 0), "the design is active: only its History has the marker");
        assert!(crate::scenario::handle_at(&format!("row:browser-feature:{scope}:{block}")).is_some(), "the placement's History is open");
        let at_root = crate::scenario::handle_at("browser:rollback").unwrap();

        h.app.run("component.activate", json!({"component":comp,"occurrence":path[0]})).unwrap();
        assert_eq!(drawn(&mut h), (1, 0), "the bracket is active: only its History has the marker");
        let at_bracket = crate::scenario::handle_at("browser:rollback").unwrap();
        assert!(at_bracket.y > at_root.y, "the marker moved down into the bracket's History");

        // Rolled back in the bracket, then the design made active: the bracket's History keeps a
        // faint marker where it is rolled back, and the design's History has the one that drags.
        let position = h.app.session.doc.features.iter().position(|f| f.id == block).unwrap();
        h.app.run("timeline.roll_to", json!({"position":position})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(drawn(&mut h), (1, 0), "rolled back in the active bracket: its marker drags");
        h.app.run("component.activate", json!({"component":0})).unwrap();
        assert_eq!(drawn(&mut h), (1, 1), "the bracket is inactive but rolled back: a faint marker");
        assert!(crate::scenario::handle_at("browser:rollback").unwrap().y < at_bracket.y, "the marker that drags is the design's");

        // The rolled-back feature in a timeline folder (#7221): the faint marker comes before the
        // folder's header, and there is still only one.
        h.app.run("timeline.group", json!({"features":[block],"name":"Blocks"})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(drawn(&mut h), (1, 1), "in a folder: still one faint marker, before the header");
    }

    /// The History marker in the browser moves only up and down, so the pointer over it shows
    /// up-and-down arrows, not the grab cursor Windows draws as a four-way move cross.
    #[test]
    fn browser_history_marker_shows_up_and_down_arrows() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"name":"Block","body_name":"Cube"})).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.frames(3);
        let marker = crate::scenario::handle_at("browser:rollback").unwrap();
        h.call("ui.move", json!({"x": marker.x, "y": marker.y}));
        h.frames(2);
        assert_eq!(h.output.cursor_icon, egui::CursorIcon::ResizeVertical, "up and down arrows over the marker");
    }

    /// #7221: the history in the browser shows the timeline folders as the vertical History
    /// does: a header with the folder's features under it, closed with the same fold, a marker
    /// drop above the header rolls the whole folder back, and a click picks the folder.
    #[test]
    fn browser_history_mode_shows_timeline_folders() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"name":"First","body_name":"A"})).unwrap();
        let second =
            h.app.run("solid.box", json!({"length":6,"width":6,"height":6,"name":"Second","body_name":"B"})).unwrap()["feature"].as_u64().unwrap();
        let third =
            h.app.run("solid.box", json!({"length":7,"width":7,"height":7,"name":"Third","body_name":"C"})).unwrap()["feature"].as_u64().unwrap();
        let folder = ObjectId::from_json(&h.app.run("timeline.group", json!({"features":[second, third],"name":"Holes"})).unwrap()["group"]).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.frames(3);
        assert_eq!(fold_of("Holes"), Some(true), "the folder is a header row, open");
        let rows = drawn_rows();
        let top = |label: &str| rows.iter().find(|(l, ..)| l == label).map(|row| row.1.top()).unwrap();
        assert!(top("First") < top("Holes") && top("Holes") < top("Second") && top("Second") < top("Third"), "{rows:?}");

        h.step(&json!({"click": {"handle": "fold:Holes"}})).unwrap();
        h.frames(2);
        assert!(!crate::timeline_folders::is_open(&h.app, folder, true), "the vertical History's fold");
        assert_eq!((count("Second"), count("Third")), (0, 0), "a closed folder shows only its header");
        assert_eq!(fold_of("Holes"), Some(false));

        let header = crate::scenario::handle_at("browser-history-folder:Holes").unwrap();
        h.step(&json!({"drag":[{"handle":"browser:rollback"},[header.x, header.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(h.app.session.doc.marker, h.app.session.doc.feature_index(second), "the whole folder is rolled back");

        h.step(&json!({"click": {"handle": "browser-history-folder:Holes"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tree.picked_timeline_groups, [folder], "a click picks the folder");
        assert!(crate::context_menu::rename_selection(&mut h.app, Pos2::ZERO), "F2 renames the picked folder");
        h.frames(2);
        assert!(h.app.menu.rename.as_ref().is_some_and(|rename| rename.inline), "in its row, not in a box");
    }

    /// #33865: in the History in the browser a folder's header row is dragged as one block: past a
    /// feature, onto another folder's header into that folder (last, when it is closed), and out
    /// again; never into itself. A feature row dropped on a header goes into the folder too.
    #[test]
    fn browser_history_folders_drag_to_reorder_nest_and_come_out() {
        let mut h = Harness::new();
        for (i, name) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
            h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[10 * i, 0, 0],"name":name,"operation":"new_body"})).unwrap();
        }
        let group = |h: &mut Harness, name: &str, feature: &str| {
            ObjectId::from_json(&h.app.run("timeline.group", json!({"features":[feature],"name":name})).unwrap()["group"]).unwrap()
        };
        let (first, second) = (group(&mut h, "First", "Two"), group(&mut h, "Second", "Four"));
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.frames(3);
        let order = |h: &Harness| h.app.session.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let parent = |h: &Harness, id| h.app.session.doc.timeline_groups.iter().find(|g| g.id == id).unwrap().parent;
        let row = |h: &Harness, name: &str| {
            let id = h.app.session.doc.find_feature(name).unwrap().id;
            crate::scenario::handle_at(&format!("row:browser-feature:c0:{id}")).unwrap()
        };
        let header = |name: &str| crate::scenario::handle_at(&format!("browser-history-folder:{name}")).unwrap();
        let drag = |h: &mut Harness, from: Pos2, to: Pos2| {
            h.step(&json!({"drag":[[from.x, from.y],[to.x, to.y]]})).unwrap();
            settle_heavy(h);
            h.frames(2);
        };

        // Above One, the folder first in the history.
        let to = row(&h, "One") - vec2(0.0, 11.0);
        drag(&mut h, header("Second"), to);
        assert_eq!(order(&h), ["Four", "One", "Two", "Three"]);
        assert_eq!(parent(&h, second), None);

        // On the closed First: last in it, and it opens.
        crate::timeline_folders::set_open(&mut h.app, first, false);
        h.frames(2);
        drag(&mut h, header("Second"), header("First"));
        assert_eq!(order(&h), ["One", "Two", "Four", "Three"]);
        assert_eq!(parent(&h, second), Some(first));
        assert!(crate::timeline_folders::is_open(&h.app, first, true));

        // First onto Second, which is in it: nothing moves.
        let before = h.app.session.doc.to_json();
        drag(&mut h, header("First"), header("Second"));
        assert_eq!(h.app.session.doc.to_json(), before);

        // Below Three: out of the folder.
        let to = row(&h, "Three") + vec2(0.0, 12.0);
        drag(&mut h, header("Second"), to);
        assert_eq!(order(&h), ["One", "Two", "Three", "Four"]);
        assert_eq!(parent(&h, second), None);

        // A feature on an open folder's header: first in it.
        let three = row(&h, "Three");
        drag(&mut h, three, header("First"));
        assert_eq!(order(&h), ["One", "Three", "Two", "Four"]);
        let holds = |h: &Harness| h.app.session.doc.timeline_groups.iter().find(|g| g.id == first).unwrap().features.len();
        assert_eq!(holds(&h), 2);

        // Closed with the history marker between its features: last in it, rolled back as Two is.
        h.app.run("timeline.roll_to", json!({"position": 2})).unwrap();
        crate::timeline_folders::set_open(&mut h.app, first, false);
        h.frames(2);
        let one = row(&h, "One");
        drag(&mut h, one, header("First"));
        assert_eq!(order(&h), ["Three", "Two", "One", "Four"]);
        assert_eq!((holds(&h), h.app.session.doc.marker), (3, Some(1)));
    }

    /// #7221: a closed folder carries the worst mark of its features, Find in Timeline opens the
    /// folders around its feature, and a folder named from the vertical History's menu (marked
    /// inline but without a row) is typed in its header row.
    #[test]
    fn browser_history_closed_folder_marks_reveals_and_names() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"name":"First","body_name":"A"})).unwrap();
        let broken =
            h.app.run("solid.box", json!({"length":6,"width":6,"height":6,"name":"Broken","body_name":"B"})).unwrap()["feature"].as_u64().unwrap();
        let folder = ObjectId::from_json(&h.app.run("timeline.group", json!({"features":[broken],"name":"Holes"})).unwrap()["group"]).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        settle_heavy(&mut h);
        h.app.session.model.results.iter_mut().find(|r| r.id == broken).unwrap().error = Some("the blend is too large".into());
        crate::timeline_folders::set_open(&mut h.app, folder, false);
        h.frames(2);
        assert!(!crate::scenario::handles("status:error:Holes").is_empty(), "the closed folder shows its feature's mark");

        reveal_in_history(&mut h.app, broken);
        settle_heavy(&mut h);
        assert!(crate::timeline_folders::is_open(&h.app, folder, true), "Find in Timeline opens the folder");
        assert!(h.app.tree.reveal_feature.is_none(), "the feature row was drawn and scrolled to");

        crate::timeline_left::start_folder_rename(&mut h.app, folder);
        h.frames(2);
        assert!(h.app.menu.rename.as_ref().is_some_and(|rename| rename.inline_id.is_some()), "the header row took the rename");
    }

    /// #7221 with #9565: a row dragged between a folder's rows joins the folder, and one dragged
    /// above the folder's header lands before it, outside the folder.
    #[test]
    fn browser_history_drag_into_and_out_of_a_folder() {
        let mut h = Harness::new();
        let mut ids = Vec::new();
        for (i, name) in ["First", "Second", "Third"].into_iter().enumerate() {
            let size = 5 + i as u64;
            let r = h.app.run("solid.box", json!({"length":size,"width":size,"height":size,"name":name,"body_name":name})).unwrap();
            ids.push(r["feature"].as_u64().unwrap());
        }
        let folder =
            ObjectId::from_json(&h.app.run("timeline.group", json!({"features":[ids[1], ids[2]],"name":"Holes"})).unwrap()["group"]).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        settle_heavy(&mut h);
        let order = |h: &Harness| h.app.session.doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
        let inside = |h: &Harness| h.app.session.doc.timeline_groups.iter().find(|g| g.id == folder).map(|g| g.features.clone()).unwrap_or_default();

        let third = crate::scenario::handle_at(&format!("row:browser-feature:c0:{}", ids[2])).unwrap();
        h.step(&json!({"drag":[{"handle":format!("row:browser-feature:c0:{}", ids[0])},[third.x, third.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(order(&h), [ids[1], ids[0], ids[2]], "dropped above the folder's second row");
        assert!(inside(&h).contains(&ids[0]), "a row dropped between a folder's rows joins it: {:?}", inside(&h));

        let header = crate::scenario::handle_at("browser-history-folder:Holes").unwrap();
        h.step(&json!({"drag":[{"handle":format!("row:browser-feature:c0:{}", ids[0])},[header.x, header.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(order(&h), ids, "dropped above the header: before the folder");
        assert!(!inside(&h).contains(&ids[0]), "the header's top edge leaves the folder: {:?}", inside(&h));
    }

    /// #24336: at the first slot after a folder's last row, a row dragged straight there lands
    /// after the folder as before, and one dragged a step of the indent to the right lands last in
    /// the folder; the drop bar starts a step in to show it.
    #[test]
    fn browser_history_drag_to_the_end_of_a_folder_stays_in_it_when_dragged_right() {
        let mut h = Harness::new();
        let mut ids = Vec::new();
        for (i, name) in ["First", "Second", "Third", "Fourth"].into_iter().enumerate() {
            let size = 5 + i as u64;
            let r = h.app.run("solid.box", json!({"length":size,"width":size,"height":size,"name":name,"body_name":name})).unwrap();
            ids.push(r["feature"].as_u64().unwrap());
        }
        let folder =
            ObjectId::from_json(&h.app.run("timeline.group", json!({"features":[ids[1], ids[2]],"name":"Holes"})).unwrap()["group"]).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        settle_heavy(&mut h);
        let order = |h: &Harness| h.app.session.doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
        let inside = |h: &Harness| h.app.session.doc.timeline_groups.iter().find(|g| g.id == folder).map(|g| g.features.clone()).unwrap_or_default();
        let row = |id: u64| format!("row:browser-feature:c0:{id}");

        let fourth = crate::scenario::handle_at(&row(ids[3])).unwrap();
        h.step(&json!({"drag":[{"handle":row(ids[0])},[fourth.x, fourth.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(order(&h), [ids[1], ids[2], ids[0], ids[3]], "dropped after the folder's last row");
        assert_eq!(inside(&h), [ids[1], ids[2]], "a straight drag leaves the row after the folder");

        let first = crate::scenario::handle_at(&row(ids[0])).unwrap();
        h.step(&json!({"drag":[{"handle":row(ids[3])},[first.x + INDENT + 2.0, first.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(order(&h), [ids[1], ids[2], ids[3], ids[0]], "dropped at the first slot after the folder");
        assert_eq!(inside(&h), [ids[1], ids[2], ids[3]], "a step to the right puts the row last in the folder");

        // A step to the right where no folder ends changes nothing about the folder.
        let last = crate::scenario::handle_at(&row(ids[0])).unwrap();
        h.step(&json!({"drag":[{"handle":row(ids[0])},[last.x + INDENT + 2.0, last.y + 30.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(order(&h), [ids[1], ids[2], ids[3], ids[0]], "dropped where it was");
        assert_eq!(inside(&h), [ids[1], ids[2], ids[3]]);
    }

    /// The ordinary Browser, beside a History, has the folder entries in a feature's menu too, and
    /// its Features folder shows the folders: a header row with its features one level in, closed
    /// with the fold both Histories share.
    #[test]
    fn features_folder_makes_and_shows_timeline_folders() {
        let mut h = Harness::new();
        let mut ids = Vec::new();
        for (i, name) in ["First", "Second", "Third"].into_iter().enumerate() {
            let size = 5 + i as u64;
            let r = h.app.run("solid.box", json!({"length":size,"width":size,"height":size,"name":name,"body_name":format!("Body {name}")})).unwrap();
            ids.push(r["feature"].as_u64().unwrap());
        }
        h.app.preferences.browser_hide_features_folder = false;
        assert!(!h.app.preferences.history_in_browser);
        h.app.tree.expanded.insert("c0/features".into());
        h.frames(3);
        assert_eq!(count("Second"), 1, "the Features folder is open: {:?}", drawn_rows());

        let items = crate::context_menu::items(&h.app, &Target::Feature { id: ids[1] });
        let item = items.iter().find(|item| item.id == "ui.groupFeatures").expect("New Folder");
        assert!(item.enabled && item.label == "New Folder", "{item:?}");
        crate::context_menu::run_item(&mut h.app, item, Pos2::ZERO);
        let folder = h.app.session.doc.timeline_groups[0].id;
        assert_eq!(h.app.session.doc.timeline_groups[0].features, [ids[1]]);
        assert!(h.app.menu.rename.is_some(), "its name is typed next");
        h.app.menu.rename = None;
        h.app.run("timeline.rename_group", json!({"group": folder, "name": "Holes"})).unwrap();
        h.frames(2);
        assert_eq!((fold_of("Holes"), count("Second")), (Some(false), 0), "folded, as a new folder is in the History");

        h.step(&json!({"click": {"handle": "fold:Holes"}})).unwrap();
        h.frames(2);
        assert!(crate::timeline_folders::is_open(&h.app, folder, false), "the fold of the History bar");
        let rows = drawn_rows();
        let top = |label: &str| rows.iter().find(|(l, ..)| l == label).map(|row| row.1.top()).unwrap();
        assert!(top("First") < top("Holes") && top("Holes") < top("Second") && top("Second") < top("Third"), "{rows:?}");
    }

    /// #7221: a feature row's menu in the browser's history puts the feature in a new folder,
    /// whose name is then typed in its header row.
    #[test]
    fn browser_history_feature_menu_groups_features() {
        let mut h = Harness::new();
        let first =
            h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"name":"First","body_name":"A"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        h.frames(2);
        let items = crate::context_menu::items(&h.app, &Target::Feature { id: first });
        let item = items.iter().find(|item| item.id == "ui.groupFeatures").expect("New Folder");
        crate::context_menu::run_item(&mut h.app, item, Pos2::ZERO);
        assert_eq!(h.app.session.doc.timeline_groups.len(), 1);
        assert_eq!(h.app.session.doc.timeline_groups[0].features, [first]);
        h.frames(2);
        assert!(h.app.menu.rename.as_ref().is_some_and(|rename| rename.inline), "the new folder's name is typed in its row");
    }

    /// #14850: a long History in the Browser builds only its rows in view, and a row dragged in
    /// the middle of it, below rows passed over, lands where it is let go; the marker still drags.
    #[test]
    fn a_long_browser_history_builds_only_its_rows_in_view_and_still_drags() {
        let mut h = Harness::new();
        let (ids, _) = planes(&mut h, 90);
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        settle_heavy(&mut h);
        let order = |h: &Harness| h.app.session.doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
        let handle = |id: u64| format!("row:browser-feature:c0:{id}");
        ROWS_WORKED.with(|n| n.set(0));
        h.frame();
        let worked = ROWS_WORKED.with(std::cell::Cell::get);
        assert!(worked < ids.len() / 2, "{worked} of {} rows built", ids.len());
        let remembered = h.app.tree.content.owner(crate::semantic_content::ContentOwner::BROWSER).unwrap().order.clone();
        assert!(ids.iter().all(|id| remembered.contains(&format!("f:{id}"))), "every row keeps its place in the row order");

        // Scrolled to the middle: the rows above were passed over, the rows in view are built.
        let card = crate::scenario::rect_of("browser:card").unwrap();
        h.call("ui.scroll", json!({"x": card.center().x, "y": card.center().y, "delta": -1000}));
        // A wheel's scroll eases in over several frames.
        h.settle();
        h.frames(60);
        assert!(crate::scenario::handle_at(&handle(ids[0])).is_none(), "the first row is out of view");
        let drawn: Vec<usize> = drawn_rows()
            .iter()
            .filter_map(|(label, rect, ..)| (card.y_range().contains(rect.center().y)).then_some(label))
            .filter_map(|label| ids.iter().position(|id| h.app.session.doc.feature(*id).is_some_and(|f| f.name == *label)))
            .collect();
        let (upper, lower) = (drawn[2], drawn[5]);
        let to = crate::scenario::handle_at(&handle(ids[upper])).unwrap();
        h.step(&json!({"drag":[{"handle":handle(ids[lower])},[to.x, to.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        let mut moved = ids.clone();
        let row = moved.remove(lower);
        moved.insert(upper, row);
        assert_eq!(order(&h), moved, "the row dropped above {upper} moves there");

        // The marker, rolled into view, still drags.
        h.app.run("timeline.roll_to", json!({"position": lower + 2})).unwrap();
        settle_heavy(&mut h);
        let above = crate::scenario::handle_at(&handle(moved[upper + 1])).unwrap();
        h.step(&json!({"drag":[{"handle":"browser:rollback"},[above.x, above.y - 8.0]]})).unwrap();
        settle_heavy(&mut h);
        assert_eq!(h.app.session.doc.marker, Some(upper + 1), "the marker drag rolls back to above that row");
        assert_eq!(order(&h), moved, "rolling back moves no feature");
    }

    /// #11945: with Features under bodies on, a body row folds open on the features that built it,
    /// in timeline order and only those; a click on one selects it. Off, the default, body rows
    /// have no fold arrow and list nothing.
    #[test]
    fn body_rows_fold_open_on_the_features_that_built_them() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"name":"Base","body_name":"Plate"})).unwrap();
        h.app
            .run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[50,0,0],"operation":"new","name":"Block","body_name":"Other"}))
            .unwrap();
        let round =
            h.app.run("solid.fillet", json!({"body":"Plate","edges":[[10,0,10]],"radius":1,"name":"Round"})).unwrap()["feature"].as_u64().unwrap();
        h.frames(3);
        assert_eq!(fold_of("Plate"), None, "off by default: no fold arrow on a body");
        assert_eq!(count("Round"), 0);

        assert_eq!(h.call("ui.prefs", json!({"browser_body_features": true}))["ok"], true);
        h.frames(2);
        assert_eq!(fold_of("Plate"), Some(false), "the body starts folded");
        assert_eq!(count("Round"), 0);
        h.step(&json!({"click": {"handle": "fold:Plate"}})).unwrap();
        h.frames(2);
        let rows = drawn_rows();
        let top = |label: &str| rows.iter().find(|(l, ..)| l == label).map(|row| row.1.top()).unwrap();
        assert_eq!((count("Base"), count("Round"), count("Block")), (1, 1, 0), "only what built Plate");
        assert!(top("Plate") < top("Base") && top("Base") < top("Round") && top("Round") < top("Other"), "under Plate, in timeline order");

        let at = rows.iter().find(|(l, ..)| l == "Round").map(|row| row.1.center()).unwrap();
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        assert_eq!(h.app.session.selection, [Sel::Feature { id: round }]);

        h.call("ui.prefs", json!({"browser_body_features": false}));
        h.frames(2);
        assert_eq!((fold_of("Plate"), count("Round")), (None, 0), "off again: as before");
    }

    /// #11945: a feature that changed two bodies is listed under each; Shift-clicking its second
    /// row takes the range from the anchor to that row, not to its first row under the other body.
    #[test]
    fn a_feature_under_two_bodies_is_a_range_end_at_each_row() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"name":"Base","body_name":"Plate"})).unwrap();
        let block = h
            .app
            .run("solid.box", json!({"length":5,"width":5,"height":10,"corner":[50,0,0],"operation":"new","name":"Block","body_name":"Other"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        // A groove along the top of both bodies, splitting neither.
        let groove = h
            .app
            .run(
                "solid.box",
                json!({"length":70,"width":2,"height":10,"corner":[-5,1,5],"operation":"cut","targets":["Plate","Other"],"name":"Groove"}),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        assert_eq!(h.call("ui.prefs", json!({"browser_body_features": true}))["ok"], true);
        h.frames(2);
        for body in ["Plate", "Other"] {
            h.step(&json!({"click": {"handle": format!("fold:{body}")}})).unwrap();
            h.frames(2);
        }
        assert_eq!(count("Groove"), 2, "listed under both bodies");
        let rows = drawn_rows();
        let at = |label: &str, last: bool| {
            let mut hits = rows.iter().filter(|(l, ..)| l == label);
            let hit = if last { hits.next_back() } else { hits.next() };
            hit.map(|row| row.1.center()).unwrap()
        };
        let (block_at, groove_at) = (at("Block", false), at("Groove", true));
        h.step(&json!({"click": [block_at.x, block_at.y]})).unwrap();
        h.step(&json!({"click": [groove_at.x, groove_at.y], "shift": true})).unwrap();
        assert_eq!(h.app.session.selection, [Sel::Feature { id: block }, Sel::Feature { id: groove }], "only the rows under Other");
    }

    /// #11318: a feature row's click goes into a dialog whose active input takes features (a
    /// pattern's Objects list), as a History row's click already did; the ordinary selection is
    /// left alone.
    #[test]
    fn a_feature_row_clicked_while_a_pattern_takes_features_goes_into_the_dialog() {
        let mut h = Harness::new();
        let r = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"name":"Block","body_name":"Block"})).unwrap();
        let id = r["feature"].as_u64().unwrap();
        h.app.tree.expanded.insert("c0/features".into());
        h.app.run("select.clear", json!({})).unwrap();
        h.settle();
        h.app.start("solid.pattern.rectangular");
        h.frames(4);
        h.step(&json!({"click": {"handle": "dialog:Object Type"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Object Type:Features"}})).unwrap();
        h.step(&json!({"click": {"handle": format!("row:browser-feature:c0:{id}")}})).unwrap();
        let picked = h.app.dialog.as_ref().map(|dialog| dialog.inputs[0].items.clone());
        assert_eq!(picked, Some(vec![Sel::Feature { id }]), "the row's click goes to the dialog");
        assert!(!h.app.session.has_selection(), "dialog picks leave the ordinary selection alone");
    }

    #[test]
    fn browser_feature_and_sketch_hover_lights_it_until_leaving() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        let round = h.app.run("solid.fillet", json!({"edges":[[0,0,10]],"radius":2,"name":"Round"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"MySketch"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature("MySketch").unwrap().id;
        h.app.tree.expanded.insert("c0/features".into());
        h.app.tree.expanded.insert("c0/sketches".into());
        h.frames(2);

        // Hovering a browser feature row sets hover_feature without selecting.
        let row_feature = crate::scenario::handle_at(&format!("row:browser-feature:c0:{round}")).unwrap();
        h.step(&json!({"move":[row_feature.x, row_feature.y]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(round));
        assert!(!h.app.session.has_selection(), "hovering doesn't select");
        h.step(&json!({"move":[5, 5]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, None);

        // Hovering a browser sketch row sets hover_feature without selecting.
        let row_sketch = crate::scenario::handle_at("row:MySketch").unwrap();
        h.step(&json!({"move":[row_sketch.x, row_sketch.y]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(sketch));
        assert!(!h.app.session.has_selection(), "hovering sketch doesn't select");
        h.step(&json!({"move":[5, 5]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, None);
    }

    #[test]
    fn timeline_hover_marks_feature_and_sketch_in_browser() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.ui.show_timeline = true;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        let round = h.app.run("solid.fillet", json!({"edges":[[0,0,10]],"radius":2,"name":"Round"})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"MySketch"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature("MySketch").unwrap().id;
        h.app.tree.expanded.insert("c0/features".into());
        h.app.tree.expanded.insert("c0/sketches".into());
        h.frames(2);

        // Hovering a feature on the timeline sets hover_feature and marks the feature in the browser.
        let item_feature = crate::scenario::handle_at("timeline:Round").unwrap();
        h.step(&json!({"move":[item_feature.x, item_feature.y]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(round));
        let mut lit = Lit::of(&mut h.app);
        assert_eq!(lit.features_from_view(&h.app), [Some(round), None]);

        // Hovering a sketch on the timeline sets hover_feature and marks the sketch in the browser.
        let item_sketch = crate::scenario::handle_at("timeline:MySketch").unwrap();
        h.step(&json!({"move":[item_sketch.x, item_sketch.y]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, Some(sketch));
        let mut lit = Lit::of(&mut h.app);
        assert_eq!(lit.features_from_view(&h.app), [Some(sketch), None]);
        let sketches = entries(&h.app, 0, "sketches");
        let sketch_entry = sketches.iter().find(|e| e.key == sketch.to_string()).unwrap();
        assert_eq!(lit.row(&h.app, sketch_entry), (false, crate::ui_kit::Mark::Here));

        // Moving the cursor away clears the hover and the browser marks.
        h.step(&json!({"move":[5, 5]})).unwrap();
        assert_eq!(h.app.viewport.hover_feature, None);
        let mut lit = Lit::of(&mut h.app);
        assert_eq!(lit.features_from_view(&h.app), [None, None]);
        assert_eq!(lit.row(&h.app, sketch_entry), (false, crate::ui_kit::Mark::None));
    }
}
