//! Feature folders in the History bar. Each folder shows as one chip with its name and how many
//! items it holds; clicking it shows what it holds, and clicking again folds it. A folder is
//! folded until it is opened, and an open folder shows the folders in it folded in turn, so they
//! open level by level. Opening or folding a folder here or in the History beside the browser is
//! one choice, kept with the design (`history_folds`): both show it the same way.
//!
//! A folder holds joints too (`timeline.group` takes them): they show after the folder's
//! features, and the joints chip after the history shows the rest. A STEP insert puts its Import
//! feature and the rigid joints that keep its parts where the file put them into a folder of its
//! own, so an inserted assembly shows as one chip.
//!
//! How folders and the automatic component fold combine is in `timeline_fold`.
use crate::ui_kit::BackingTooltipExt as _;
use std::collections::{HashMap, HashSet};

use serde_json::json;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{Document, TimelineGroup};

use crate::SolveApp;
use crate::timeline_fold::{Folder, History, Strip};
use crate::ui_kit::{HistoryGroupChip, Item, Status};

/// The key that remembers a folder was opened or folded in its design (the History beside the
/// browser uses it too; `history_folds`).
pub(crate) const KEY: &str = "timeline_group:";
/// Folders nested this deep are left out; their features show one by one.
const DEPTH_MAX: usize = 32;

fn key(id: ObjectId) -> String {
    format!("{KEY}{id}")
}

/// Whether folder `id` shows what it holds: as last opened or folded in either History, else
/// `unless_clicked` (the History beside the browser shows folders open, the History bar folded).
pub(crate) fn is_open(app: &SolveApp, id: ObjectId, unless_clicked: bool) -> bool {
    crate::history_folds::is_open(app, &key(id), unless_clicked)
}

/// Open or fold folder `id` in both Histories.
pub(crate) fn set_open(app: &mut SolveApp, id: ObjectId, open: bool) {
    crate::history_folds::set_open(app, &key(id), open);
}

/// A folder's place in the history as the History bar shows it: its features (its own and its
/// folders') by index, its own joints, and the folders in it in order. An empty folder sits where
/// the run it is in ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Span {
    pub id: ObjectId,
    pub start: usize,
    pub end: usize,
    pub joints: usize,
    pub children: Vec<Span>,
}

/// What the History bar shows of the design's folders: their places, names and joints.
#[derive(Default)]
pub(crate) struct Folders {
    pub spans: Vec<Span>,
    names: HashMap<ObjectId, String>,
    /// Each folder's own joints, in the design's order.
    pub joints: HashMap<ObjectId, Vec<u64>>,
    /// Every joint some folder shows, which the joints chip after the history leaves out.
    pub held: HashSet<u64>,
    /// Each folder's items: its features and the joints in it and its folders.
    count: HashMap<ObjectId, usize>,
}

impl Folders {
    pub(crate) fn of(doc: &Document) -> Self {
        if doc.timeline_groups.is_empty() {
            return Self::default();
        }
        let ids: Vec<u64> = doc.features.iter().map(|f| f.id).collect();
        let joints = folder_joints(doc);
        let spans = spans(&ids, &doc.timeline_groups, &joints);
        let mut count = HashMap::new();
        for span in &spans {
            count_items(span, &joints, &mut count);
        }
        // Only the folders shown hold their joints; a folder left out leaves them to the chip.
        let held = count.keys().filter_map(|id| joints.get(id)).flatten().copied().collect();
        let names = doc.timeline_groups.iter().map(|g| (g.id, g.name.clone())).collect();
        Self { spans, names, joints, held, count }
    }

    pub(crate) fn name(&self, id: ObjectId) -> &str {
        self.names.get(&id).map_or("Folder", String::as_str)
    }

    /// The deepest folder whose run holds the slot between features `slot - 1` and `slot`, as a
    /// dropped feature joins it. A slot at a folder's edge is outside it, except the first slot
    /// of a folder in `past` (open, dropped on its chip or after it), so a folder of one feature
    /// takes drops too (#18471), and the last slot of a folder in `within` (open, dropped in its
    /// tray right of its last feature), so a feature can go last in a folder (#24332).
    pub(crate) fn at_slot(&self, slot: usize, past: &[ObjectId], within: &[ObjectId]) -> Option<ObjectId> {
        let mut level = &self.spans;
        let mut found = None;
        let holds = |s: &&Span| {
            (slot < s.end && (s.start < slot || (s.start == slot && past.contains(&s.id))))
                || (s.start < slot && slot == s.end && within.contains(&s.id))
        };
        while let Some(span) = level.iter().find(holds) {
            found = Some(span.id);
            level = &span.children;
        }
        found
    }
}

/// A folder's items, and those of the folders in it, into `count`. Returns them.
fn count_items(span: &Span, joints: &HashMap<ObjectId, Vec<u64>>, count: &mut HashMap<ObjectId, usize>) -> usize {
    let own = joints.get(&span.id).map_or(0, Vec::len);
    let nested: usize = span.children.iter().map(|c| count_items(c, joints, count) - (c.end - c.start)).sum();
    let total = (span.end - span.start) + own + nested;
    count.insert(span.id, total);
    total
}

/// Each folder's parent and depth, following only parents that are there (a missing parent
/// makes a folder outermost). A loop of parents (a damaged design) or a folder nested
/// `DEPTH_MAX` deep leaves the folder out (`None`): its features show one by one.
fn levels(folders: &[TimelineGroup]) -> HashMap<ObjectId, Option<(Option<ObjectId>, usize)>> {
    let parent: HashMap<ObjectId, Option<ObjectId>> = folders.iter().map(|g| (g.id, g.parent.filter(|p| *p != g.id))).collect();
    let up = |id: ObjectId| parent.get(&id).copied().flatten().filter(|p| parent.contains_key(p));
    folders
        .iter()
        .map(|g| {
            let mut depth = 0;
            let mut at = up(g.id);
            while let Some(p) = at {
                depth += 1;
                if depth >= DEPTH_MAX {
                    break;
                }
                at = up(p);
            }
            (g.id, at.is_none().then_some((up(g.id), depth)))
        })
        .collect()
}

/// The folders' places for features `ids` (in history order), outermost first. Every feature of
/// a folder or of the folders in it counts toward its run, so a damaged design whose folder is
/// not one run still shows each feature once (`timeline_fold::entries` cuts runs that overlap).
pub(crate) fn spans(ids: &[u64], folders: &[TimelineGroup], joints: &HashMap<ObjectId, Vec<u64>>) -> Vec<Span> {
    let position: HashMap<u64, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let levels = levels(folders);
    let kept = |id: &ObjectId| levels.get(id).copied().flatten();
    // Each folder's run, from its own features and then its folders', deepest first.
    let mut run: HashMap<ObjectId, (usize, usize)> = HashMap::new();
    for g in folders.iter().filter(|g| kept(&g.id).is_some()) {
        let mut own = g.features.iter().filter_map(|f| position.get(f).copied()).peekable();
        if own.peek().is_some() {
            let (lo, hi) = own.fold((usize::MAX, 0), |(lo, hi), i| (lo.min(i), hi.max(i + 1)));
            run.insert(g.id, (lo, hi));
        }
    }
    let mut by_depth: Vec<(usize, ObjectId, Option<ObjectId>)> = folders.iter().filter_map(|g| kept(&g.id).map(|(p, d)| (d, g.id, p))).collect();
    by_depth.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, id, parent) in &by_depth {
        if let (Some(parent), Some((lo, hi))) = (parent, run.get(id).copied()) {
            let entry = run.entry(*parent).or_insert((lo, hi));
            *entry = (entry.0.min(lo), entry.1.max(hi));
        }
    }
    let mut children: HashMap<Option<ObjectId>, Vec<ObjectId>> = HashMap::new();
    for (_, id, parent) in by_depth.iter().rev() {
        children.entry(*parent).or_default().push(*id);
    }
    build(None, ids.len(), &children, &run, joints)
}

fn build(
    parent: Option<ObjectId>,
    end: usize,
    children: &HashMap<Option<ObjectId>, Vec<ObjectId>>,
    run: &HashMap<ObjectId, (usize, usize)>,
    joints: &HashMap<ObjectId, Vec<u64>>,
) -> Vec<Span> {
    let mut out: Vec<Span> = children
        .get(&parent)
        .into_iter()
        .flatten()
        .map(|id| {
            let (start, stop) = run.get(id).copied().unwrap_or((end, end));
            Span { id: *id, start, end: stop, joints: joints.get(id).map_or(0, Vec::len), children: build(Some(*id), stop, children, run, joints) }
        })
        .collect();
    out.sort_by_key(|s| (s.start, s.start == s.end, s.id));
    out
}

/// The joints in `folder` and in the folders inside it, at any depth: the ones whose marks a
/// folded folder carries (#27039).
pub(crate) fn joints_within(doc: &Document, folder: ObjectId) -> Vec<u64> {
    let mut folders = vec![folder];
    let mut out = Vec::new();
    // A folder is visited once, so a parent cycle in a damaged design cannot loop.
    let mut seen = HashSet::new();
    while let Some(id) = folders.pop() {
        if !seen.insert(id) {
            continue;
        }
        for group in &doc.timeline_groups {
            if group.id == id {
                out.extend(group.joints.iter().copied());
            } else if group.parent == Some(id) {
                folders.push(group.id);
            }
        }
    }
    out
}

/// Each folder's own joints, in the design's joint order; ids no joint has any more are left out.
fn folder_joints(doc: &Document) -> HashMap<ObjectId, Vec<u64>> {
    let folder_of: HashMap<u64, ObjectId> = doc.timeline_groups.iter().flat_map(|g| g.joints.iter().map(move |j| (*j, g.id))).collect();
    let mut out: HashMap<ObjectId, Vec<u64>> = HashMap::new();
    for joint in &doc.assembly.joints {
        if let Some(folder) = folder_of.get(&joint.id) {
            out.entry(*folder).or_default().push(joint.id);
        }
    }
    out
}

/// The innermost folder that holds every one of `features` and the folders `groups` (directly or
/// in its folders): where a folder made of them goes, so grouping features inside a folder nests
/// the new one there.
pub(crate) fn group_parent(folders: &[TimelineGroup], features: &[u64], groups: &[ObjectId]) -> Option<ObjectId> {
    solidcraft_engine::doc::common_timeline_group(folders, features, groups)
}

/// The folder entries of a right-click menu on `features` and the folders `groups`, the same in
/// every History layout and in the Browser: New Folder, Move to Folder with the design's folders,
/// and Move out of Folder when one of them is in a folder.
pub(crate) fn menu_items(app: &SolveApp, features: &[u64], groups: &[ObjectId]) -> Vec<Item> {
    let folders = &app.session.doc.timeline_groups;
    let parent = group_parent(folders, features, groups);
    let mut items = vec![
        Item::action("ui.groupFeatures", "New Folder", "feature_group")
            .with(moving(features, groups, "parent", parent))
            .off_because(app.session.folder_refusal(features, groups, parent)),
    ];
    let to = destinations(app, features, groups);
    let none = to.iter().all(|item| !item.enabled).then(|| tr!("timeline.no_other_folder").to_string());
    items.push(Item::submenu("ui.moveToFolder", "Move to Folder", "feature_group", to).off_because(none));
    let inside = |g: &TimelineGroup| (groups.contains(&g.id) && g.parent.is_some()) || g.features.iter().any(|f| features.contains(f));
    if folders.iter().any(inside) {
        items.push(Item::action("timeline.move_to_group", "Move out of Folder", "feature_group").with(moving(features, groups, "group", None)));
    }
    items
}

/// The parameters of a folder command on `features` and `groups`, with the folder `at` as `key`.
fn moving(features: &[u64], groups: &[ObjectId], key: &str, at: Option<ObjectId>) -> serde_json::Value {
    let mut params = json!({ key: at });
    if !features.is_empty() {
        params["features"] = json!(features);
    }
    if !groups.is_empty() {
        params["groups"] = json!(groups);
    }
    params
}

/// The design's folders in history order, each one level in from the folder around it, to move
/// `features` and `groups` into. The folder that holds them all already is off, and a folder that
/// moves is left out with the folders in it.
pub(crate) fn destinations(app: &SolveApp, features: &[u64], groups: &[ObjectId]) -> Vec<Item> {
    let doc = &app.session.doc;
    let holds = |id: ObjectId| {
        doc.timeline_groups.iter().filter(|g| groups.contains(&g.id)).all(|g| g.parent == Some(id))
            && doc.timeline_groups.iter().find(|g| g.id == id).is_some_and(|g| features.iter().all(|f| g.features.contains(f)))
    };
    let folders = Folders::of(doc);
    let mut items = Vec::new();
    // The folders still to list, the next one last. `Folders` nests them `DEPTH_MAX` deep at most.
    let mut level: Vec<(&Span, usize)> = folders.spans.iter().rev().map(|span| (span, 0)).collect();
    while let Some((span, depth)) = level.pop() {
        if groups.contains(&span.id) {
            continue;
        }
        let already = holds(span.id).then(|| tr!("timeline.already_in_folder").to_string());
        let mut item = Item::action("timeline.move_to_group", folders.name(span.id), "feature_group")
            .with(moving(features, groups, "group", Some(span.id)))
            .off_because(already);
        item.indent = depth;
        items.push(item);
        level.extend(span.children.iter().rev().map(|child| (child, depth + 1)));
    }
    items
}

/// New Folder or Move to Folder started without parameters (command search, a key): on the
/// features and folders selected in the History or the Browser. Without any, New Folder makes an
/// empty folder and Move to Folder says what to select.
pub(crate) fn start(app: &mut SolveApp, id: &str, opener: Option<egui::Rect>) {
    let features = crate::timeline::selected_feature_ids(app);
    let groups = app.tree.picked_timeline_groups.clone();
    if id == "timeline.group" {
        let parent = group_parent(&app.session.doc.timeline_groups, &features, &groups);
        let at = opener.or(app.viewport.rect).map_or(egui::pos2(300.0, 200.0), |rect| rect.center());
        group(app, &features, &groups, parent, at);
    } else if features.is_empty() && groups.is_empty() {
        app.set_status(tr!(app, "timeline.move_to_folder_none").to_owned(), true);
    } else if destinations(app, &features, &groups).iter().all(|item| !item.enabled) {
        app.set_status(tr!(app, "timeline.no_other_folder").to_owned(), true);
    } else {
        app.open_choice_menu(opener, crate::context_menu::Target::MoveToFolder);
    }
}

/// A new folder of `features` and the folders `groups` in `parent`, folded, with its name to type
/// at `at` (New Folder in a menu, [`menu_items`]).
pub(crate) fn group(app: &mut SolveApp, features: &[u64], groups: &[ObjectId], parent: Option<ObjectId>, at: egui::Pos2) -> Option<ObjectId> {
    let made = app.run("timeline.group", moving(features, groups, "parent", parent)).ok()?;
    let folder = made.get("group").and_then(ObjectId::from_json)?;
    set_open(app, folder, false);
    crate::context_menu::start_rename(app, crate::context_menu::RenameWhat::TimelineGroup(folder), at);
    Some(folder)
}

/// Draws a folder's chip with its top left at `at`; a click shows what it holds or folds it, and
/// its menu also renames, ungroups or selects it, or rolls the marker after it. Returns its width.
pub(crate) fn folder_chip(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    p: &egui::Painter,
    at: egui::Pos2,
    folder: &Folder,
    history: &History,
    strip: &Strip,
) -> f32 {
    let name = history.folders.name(folder.id).to_string();
    let weld_part = crate::timeline::weld_part_of(app, folder.id);
    // While the bar shows one component's features, a folder counts those and its own joints.
    let own_joints = history.folders.joints.get(&folder.id).map_or(0, Vec::len);
    let count = match history.within {
        Some(_) => folder.end - folder.start + own_joints,
        None => history.folders.count.get(&folder.id).copied().unwrap_or(folder.end - folder.start),
    };
    let joints = count.saturating_sub(folder.end - folder.start);
    let state = history.inside(folder.start, folder.end, folder.open);
    // A joint inside in error marks it as a feature inside does (#27039).
    let (joint_status, joint_tip) = crate::dialogs_assembly::worst_joint_status(app, &joints_within(&app.session.doc, folder.id));
    let picked = app.tree.picked_timeline_groups.contains(&folder.id)
        || (!folder.open && history.folders.joints.get(&folder.id).is_some_and(|j| j.iter().any(|j| app.tree.picked_joints.contains(j))));
    let icon = crate::timeline::folder_kind_icon(app, folder.id).unwrap_or("feature_group");
    // (a weld-on part is one step to the user: its icon, and how many of it there are)
    let placed = weld_part.map(|part| app.session.doc.occurrences.iter().filter(|o| o.component == part).count());
    let chip = HistoryGroupChip {
        icon,
        name: if weld_part.is_some() { "" } else { &name },
        count: placed.unwrap_or(count),
        open: folder.open,
        selected: state.selected || picked,
        hovered: state.hovered,
        dim: history.view.index(folder.start) >= strip.marker && folder.start < folder.end,
        error: state.error || joint_status == Some(Status::Error),
        warning: state.warning || joint_status == Some(Status::Warning),
        accent: strip.accent,
    };
    let rect = egui::Rect::from_min_size(at, chip.size(p));
    let response = ui.interact(rect, ui.scope_id().with(("feature_folder", folder.id)), egui::Sense::click());
    if let Some(status) = joint_status {
        crate::scenario::publish_handle(&format!("timeline-folder-joint-status:{}:{name}", status.icon()), rect.center());
    }
    crate::scenario::publish_target(&format!("timeline-folder-chip:{name}"), rect);
    chip.paint(p, rect, response.hover_pos());
    let features = folder.end - folder.start;
    let what = match joints {
        0 => counted(features, "feature"),
        _ => format!("{} and {}", counted(features, "feature"), counted(joints, "joint")),
    };
    let tip = if folder.open { "click to fold them" } else { "click to show each one" };
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    // A failed feature inside outranks a joint's warning: the tip then names no joint.
    let joint_tip = joint_tip.filter(|_| !(state.error && joint_status == Some(Status::Warning)));
    let response = match joint_tip {
        // The joint in error first, then what the folder holds.
        Some(mut why) => {
            why.tail = format!("{name}: {what}, {tip}");
            response.backing_on_hover_status(&why)
        }
        None => response.backing_on_hover_text(format!("{name}: {what}, {tip}")),
    };
    let on_arrow = HistoryGroupChip::on_arrow(rect, response.interact_pointer_pos());
    if weld_part.is_some() && !on_arrow {
        if response.double_clicked() {
            crate::timeline::edit_weld_part(app, folder.id);
        } else if response.clicked() {
            app.tree.picked_joints.clear();
            app.tree.picked_timeline_groups = vec![folder.id];
        }
    } else if response.clicked() {
        set_open(app, folder.id, !folder.open);
    }
    folder_menu(app, &response, folder, &history.view, rect.left_bottom());
    rect.width()
}

/// `n` things: "1 feature", "3 features".
fn counted(n: usize, thing: &str) -> String {
    if n == 1 { format!("1 {thing}") } else { format!("{n} {thing}s") }
}

fn folder_menu(app: &mut SolveApp, response: &egui::Response, folder: &Folder, view: &crate::timeline_fold::View, at: egui::Pos2) {
    if !crate::ui_kit::Menu::context_active(response) {
        return;
    }
    let mut items = vec![
        Item::action("fold", if folder.open { "Fold Features" } else { "Show Each Feature" }, "list"),
        Item::action("rename", "Rename", "rename"),
    ];
    items.extend(crate::timeline::edit_holes_item(app, folder.id));
    // On a picked folder the folder entries act on everything picked with it, as in the other layouts.
    let picked = &app.tree.picked_timeline_groups;
    items.extend(if picked.contains(&folder.id) {
        menu_items(app, &crate::timeline::selected_feature_ids(app), picked)
    } else {
        menu_items(app, &[], &[folder.id])
    });
    let modify = if picked.len() > 1 && picked.contains(&folder.id) {
        crate::timeline_left::suppress_folders_submenu(app, picked, true)
    } else {
        crate::timeline_left::suppress_folders_submenu(app, &[folder.id], false)
    };
    let mut ungroup = Item::action("ungroup", "Ungroup", "feature_group");
    ungroup.tip = Some(tr!(app, "timeline.ungroup_tip").into());
    items.extend([
        ungroup,
        Item::sep(),
        Item::action("select", "Select Features", "select"),
        modify,
        Item::action("roll", "Roll History Marker Here", "rollback"),
    ]);
    if let Some(picked) = crate::ui_kit::Menu::context_items(response, &items) {
        match picked.id.as_str() {
            "fold" => set_open(app, folder.id, !folder.open),
            "rename" => crate::context_menu::start_rename(app, crate::context_menu::RenameWhat::TimelineGroup(folder.id), at),
            "ungroup" => {
                app.tree.picked_timeline_groups.retain(|g| *g != folder.id);
                let _ = app.run("timeline.ungroup", json!({"group":folder.id}));
            }
            "select" => {
                let features = &app.session.doc.features;
                let items: Vec<_> = view
                    .indices(folder.start, folder.end)
                    .into_iter()
                    .filter_map(|i| features.get(i))
                    .map(|f| json!({"type":"feature","id":f.id}))
                    .collect();
                crate::browser::let_go_of_picks(app);
                app.tree.picked_timeline_groups.clear();
                let _ = app.run("select.set", json!({"items":items}));
            }
            "roll" => {
                let end = view.index(folder.end);
                let position = if end >= app.session.doc.features.len() { json!({}) } else { json!({"position":end}) };
                let _ = app.run_heavy("timeline.roll_to", position);
            }
            "ui.history.suppressFolders" => {
                crate::timeline_left::run_selection_item(app, &picked);
            }
            "ui.groupFeatures" | "timeline.move_to_group" => crate::context_menu::run_item(app, &picked, at),
            _ => {
                crate::timeline::run_holes_item(app, &picked);
            }
        }
    }
}

/// Where a feature dropped at `slot` goes: `timeline.reorder` while it stays in its folder (or
/// out of every folder), else `timeline.move_many` into the folder the slot is in (or out of
/// folders), so a feature dropped between an open folder's features joins it.
/// `active`: the drop lands before the history marker, which sits at `marker_slot`; crossing it
/// rolls the feature back or forward in the same step. `past`: the open folders whose chip the
/// drop is on or right of; `within`: those whose tray's right edge the drop is left of.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drop_feature(
    app: &mut SolveApp,
    folders: &Folders,
    id: u64,
    slot: usize,
    active: bool,
    marker_slot: usize,
    past: &[ObjectId],
    within: &[ObjectId],
) {
    let target = folders.at_slot(slot, past, within);
    let from = app.session.doc.feature_index(id).unwrap_or(0);
    let home = app.session.doc.timeline_groups.iter().find(|g| g.features.contains(&id)).map(|g| g.id);
    if home == target {
        // Dropping after itself means the slot shifts by one.
        let to = if slot > from { slot - 1 } else { slot };
        if to != from || active != (from < marker_slot) {
            let _ = app.run_heavy("timeline.reorder", json!({ "feature": id, "position": to, "active": active }));
        }
    } else {
        let _ = app.run_heavy("timeline.move_many", json!({ "features": [id], "group": target, "position": slot, "active": active }));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use solidcraft_engine::doc::TimelineGroup;
    use solidcraft_engine::doc::ids::ObjectId;

    use super::{Span, group_parent, spans};
    use crate::scenario::Harness;

    fn folder(id: u64, parent: Option<u64>, features: &[u64]) -> TimelineGroup {
        let (id, parent) = (ObjectId::numbered(id), parent.map(ObjectId::numbered));
        TimelineGroup { id, name: format!("F{id}"), parent, features: features.to_vec(), joints: Vec::new() }
    }

    fn span(id: u64, start: usize, end: usize, children: Vec<Span>) -> Span {
        Span { id: ObjectId::numbered(id), start, end, joints: 0, children }
    }

    fn add_plane(h: &mut Harness, name: &str, offset: i32) -> u64 {
        h.app.run("construct.plane.offset", serde_json::json!({"base":"XY","offset":offset,"name":name})).unwrap();
        h.app.session.doc.find_feature(name).unwrap().id
    }

    fn members(h: &Harness, id: ObjectId) -> &[u64] {
        &h.app.session.doc.timeline_groups.iter().find(|g| g.id == id).unwrap().features
    }

    /// The marker follows the last feature of Inner, with another feature of Outer still
    /// rolled back. Folding Inner puts that same slot outside it (#33864).
    fn at_inner_folder_end() -> (Harness, [u64; 3], ObjectId, ObjectId) {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("view.history_layout", json!({"dock":"bottom"})).unwrap();
        let a = add_plane(&mut h, "A", 0);
        let b = add_plane(&mut h, "B", 10);
        let c = add_plane(&mut h, "C", 20);
        let make = |h: &mut Harness, p| ObjectId::from_json(&h.app.run("timeline.group", p).unwrap()["group"]).unwrap();
        let outer = make(&mut h, json!({"name":"Outer","features":[a,b,c]}));
        let inner = make(&mut h, json!({"name":"Inner","features":[a,b],"parent":outer}));
        super::set_open(&mut h.app, outer, true);
        super::set_open(&mut h.app, inner, true);
        h.app.run("timeline.roll_to", json!({"feature":b})).unwrap();
        (h, [a, b, c], outer, inner)
    }

    #[test]
    fn a_feature_at_the_end_of_an_open_history_folder_joins_it() {
        use serde_json::json;
        let (mut h, [a, b, c], outer, inner) = at_inner_folder_end();
        let inserted = add_plane(&mut h, "Inserted", 30);
        assert_eq!(members(&h, inner), [a, b, inserted]);
        assert_eq!(members(&h, outer), [c]);
        assert_eq!(h.app.session.doc.marker, Some(3));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(members(&h, inner), [a, b]);
        super::set_open(&mut h.app, inner, false);
        let outside = add_plane(&mut h, "Outside", 40);
        assert_eq!(members(&h, outer), [outside, c]);
        assert_eq!(members(&h, inner), [a, b]);
    }

    #[test]
    fn box_dialog_ok_follows_the_open_folder_at_the_marker() {
        use serde_json::json;
        let (mut h, [a, b, c], outer, inner) = at_inner_folder_end();
        let add_box = |h: &mut Harness| {
            h.settle();
            h.app.start("solid.box");
            h.frames_after_preview(5);
            h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
            h.settle();
            assert!(h.app.dialog.is_none());
            assert_eq!(h.app.session.doc.features.len(), 4);
            assert_eq!(h.app.session.doc.marker, Some(3));
            h.app.session.doc.features[2].id
        };
        let inserted = add_box(&mut h);
        assert_eq!(members(&h, inner), [a, b, inserted]);
        assert_eq!(members(&h, outer), [c]);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(members(&h, inner), [a, b]);
        assert_eq!(h.app.session.doc.marker, Some(2));
        super::set_open(&mut h.app, inner, false);
        let outside = add_box(&mut h);
        assert_eq!(members(&h, outer), [outside, c]);
        assert_eq!(members(&h, inner), [a, b]);
    }

    #[test]
    fn a_hidden_history_does_not_use_remembered_open_folders() {
        use serde_json::json;
        let (mut h, [a, b, c], outer, inner) = at_inner_folder_end();
        h.app.run("view.timeline", json!({})).unwrap();
        assert!(!crate::timeline::panel_open(&h.app));
        let inserted = add_plane(&mut h, "Inserted", 30);
        assert_eq!(members(&h, outer), [inserted, c]);
        assert_eq!(members(&h, inner), [a, b]);
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
        assert_eq!(crate::timeline_fold::open_folder_at_marker(&h.app), Some(inner));
        h.app.run("view.browser", json!({})).unwrap();
        assert!(!crate::browser::panel_open(&h.app));
        assert_eq!(crate::timeline_fold::open_folder_at_marker(&h.app), None);
    }

    /// Move to Folder lists the design's folders, nested ones one level in: the one that holds the
    /// feature is off and says so, and a folder that moves is left out with those in it. Picking
    /// one moves the feature there, though it was not next to it; Move out of Folder takes it out.
    #[test]
    fn move_to_folder_lists_the_folders_and_moves_the_feature() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        for (i, name) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
            let corner = [20.0 * i as f64, 0.0, 0.0];
            h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": corner, "operation": "new_body", "name": name})).unwrap();
        }
        let id = |h: &crate::scenario::Harness, name: &str| h.app.session.doc.find_feature(name).unwrap().id;
        let (a, e) = (id(&h, "A"), id(&h, "E"));
        let entry = |items: &[super::Item], id: &str| items.iter().find(|item| item.id == id).cloned();

        // No folder yet: off, with the reason. Nothing to move out of.
        let items = super::menu_items(&h.app, &[e], &[]);
        let to = entry(&items, "ui.moveToFolder").unwrap();
        assert!(!to.enabled && to.tip.is_some() && to.children.is_empty(), "{to:?}");
        assert!(entry(&items, "timeline.move_to_group").is_none());

        let made = |h: &mut crate::scenario::Harness, p| ObjectId::from_json(&h.app.run("timeline.group", p).unwrap()["group"]).unwrap();
        let outer = made(&mut h, json!({"name": "Outer", "features": ["A", "B"]}));
        let inner = made(&mut h, json!({"name": "Inner", "features": ["B"], "parent": outer}));
        let rows = |h: &crate::scenario::Harness, features: &[u64], groups: &[ObjectId]| -> Vec<(String, usize, bool)> {
            super::destinations(&h.app, features, groups).into_iter().map(|item| (item.label, item.indent, item.enabled)).collect()
        };
        assert_eq!(rows(&h, &[e], &[]), [("Outer".to_string(), 0, true), ("Inner".to_string(), 1, true)]);
        assert_eq!(rows(&h, &[a], &[]), [("Outer".to_string(), 0, false), ("Inner".to_string(), 1, true)], "A is in Outer");
        assert_eq!(rows(&h, &[], &[inner]), [("Outer".to_string(), 0, false)], "a folder can't go into itself");
        assert!(rows(&h, &[], &[outer]).is_empty());

        let items = super::menu_items(&h.app, &[e], &[]);
        let to = entry(&items, "ui.moveToFolder").unwrap();
        assert!(to.enabled);
        crate::context_menu::run_item(&mut h.app, &to.children[0], egui::Pos2::ZERO);
        h.settle();
        let holds =
            |h: &crate::scenario::Harness, folder| h.app.session.doc.timeline_groups.iter().find(|g| g.id == folder).unwrap().features.clone();
        assert_eq!(holds(&h, outer), [a, e]);

        let items = super::menu_items(&h.app, &[e], &[]);
        let out = entry(&items, "timeline.move_to_group").expect("Move out of Folder");
        crate::context_menu::run_item(&mut h.app, &out, egui::Pos2::ZERO);
        h.settle();
        assert_eq!(holds(&h, outer), [a]);
    }

    /// New Folder and Move to Folder from the command search act on the selected features: the
    /// first asks for the name, the second for the folder, and without a selection it says so.
    #[test]
    fn folder_commands_from_the_search_take_the_selection() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
            let corner = [20.0 * i as f64, 0.0, 0.0];
            h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": corner, "operation": "new_body", "name": name})).unwrap();
        }
        for query in ["folder", "group"] {
            let found = crate::modules::command_search::search(&h.app, query);
            for id in ["timeline.group", "timeline.move_to_group"] {
                assert!(found.iter().any(|row| row.0 == id), "{query} finds {id}");
            }
        }
        let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        h.app.run("select.clear", json!({})).unwrap();
        h.app.start("timeline.move_to_group");
        assert!(h.app.viewport.context_menu.is_none(), "nothing is selected to move");

        h.app.run("select.set", json!({"items": [{"type": "feature", "id": ids[0]}]})).unwrap();
        h.app.start("timeline.group");
        let folder = h.app.session.doc.timeline_groups[0].clone();
        assert_eq!(folder.features, [ids[0]]);
        assert!(h.app.menu.rename.is_some());
        h.app.menu.rename = None;

        h.app.run("select.set", json!({"items": [{"type": "feature", "id": ids[2]}]})).unwrap();
        h.app.start("timeline.move_to_group");
        assert!(h.app.viewport.context_menu.is_some() && h.app.menu.target == crate::context_menu::Target::MoveToFolder);
        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::MoveToFolder);
        crate::context_menu::run_item(&mut h.app, &items[0], egui::Pos2::ZERO);
        h.settle();
        assert_eq!(h.app.session.doc.timeline_groups[0].features, [ids[0], ids[2]]);
    }

    /// A folder's run takes in its folders' features; folders sit in history order, an empty one
    /// where its parent's run ends.
    #[test]
    fn spans_nest_in_history_order() {
        let ids: Vec<u64> = (100..110).collect();
        let folders =
            [folder(1, None, &[102, 103]), folder(2, Some(1), &[104, 105]), folder(3, None, &[107]), folder(4, Some(1), &[]), folder(5, None, &[])];
        let got = spans(&ids, &folders, &HashMap::new());
        assert_eq!(got, vec![span(1, 2, 6, vec![span(2, 4, 6, vec![]), span(4, 6, 6, vec![])]), span(3, 7, 8, vec![]), span(5, 10, 10, vec![])]);
    }

    /// A damaged design's loops of parents, missing parents and very deep nesting end without
    /// hanging, and leave out only the folders they can't place.
    #[test]
    fn spans_survive_loops_missing_parents_and_deep_nesting() {
        let ids: Vec<u64> = (0..200).collect();
        let mut folders = vec![folder(1, Some(2), &[1]), folder(2, Some(1), &[2]), folder(3, Some(99), &[5]), folder(4, Some(4), &[6])];
        folders.extend((10..60).map(|id| folder(id, (id > 10).then(|| id - 1), &[100 + id])));
        let got = spans(&ids, &folders, &HashMap::new());
        let ids: Vec<u64> = got.iter().filter_map(|s| s.id.number()).collect();
        assert!(!ids.contains(&1) && !ids.contains(&2), "a loop of parents is left out: {ids:?}");
        assert!(ids.contains(&3) && ids.contains(&4), "a missing parent or a folder its own parent is outermost: {ids:?}");
        let mut depth = 0;
        let mut at = got.iter().find(|s| s.id == ObjectId::numbered(10));
        while let Some(s) = at {
            depth += 1;
            at = s.children.first();
        }
        assert_eq!(depth, super::DEPTH_MAX, "nesting stops at the deepest allowed level");
    }

    /// An inserted assembly's one rigid group holds its sub-assemblies' contents too, at any
    /// depth, so there are no joints for its folder or for the joints chip after the history.
    #[test]
    fn an_import_holds_its_sub_assemblies_with_one_rigid_group() {
        use serde_json::json;
        use solidcraft_engine::Session;
        let run = |s: &mut Session, command: &str, params: serde_json::Value| s.execute(command, &params).unwrap();
        // Outer holds a plate and Inner, placed twice: the file nests Inner in Outer.
        let mut s = solidcraft_engine_app::session();
        run(&mut s, "component.create", json!({"name": "Outer"}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 5, "body_name": "Plate"}));
        run(&mut s, "component.create", json!({"name": "Inner"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut s, "component.activate", json!({"component": "Outer"}));
        run(&mut s, "occurrence.copy", json!({"component": "Inner", "translate": [0, 0, 30]}));
        let dir = std::env::temp_dir().join(format!("solidcraft-timeline-folders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("nested.step").to_string_lossy().to_string();
        run(&mut s, "file.export", json!({"path": path}));

        let mut s = solidcraft_engine_app::session();
        let folder = ObjectId::from_json(&run(&mut s, "file.insert_step", json!({"path": path, "folder": true}))["group"]).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        // One rigid group holds the plate and both Inner placements; the folder holds the feature.
        let [group] = s.doc.assembly.rigid_groups.as_slice() else { panic!("one rigid group: {:?}", s.doc.assembly.rigid_groups) };
        assert!(s.doc.rigid_group_members(group).len() >= 3, "the plate and both Inner placements are held");
        assert!(super::Folders::of(&s.doc).joints.get(&folder).is_none_or(Vec::is_empty), "no joints to put in the folder");
    }

    /// A new folder goes in the innermost folder holding all the features grouped.
    #[test]
    fn a_new_folder_nests_where_all_its_features_are() {
        let folders = [folder(1, None, &[1, 2]), folder(2, Some(1), &[3, 4]), folder(3, None, &[9])];
        assert_eq!(group_parent(&folders, &[3, 4], &[]), Some(ObjectId::numbered(2)));
        assert_eq!(group_parent(&folders, &[2, 3], &[]), Some(ObjectId::numbered(1)));
        assert_eq!(group_parent(&folders, &[4, 9], &[]), None);
        assert_eq!(group_parent(&folders, &[5], &[]), None);
        assert_eq!(group_parent(&folders, &[], &[]), None);
    }
}
