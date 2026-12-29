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
use crate::ui_kit::{HistoryGroupChip, Status};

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

/// The innermost folder that holds every one of `features` (directly or in its folders): where
/// a folder made of them goes, so grouping features inside a folder nests the new one there.
pub(crate) fn group_parent(folders: &[TimelineGroup], features: &[u64]) -> Option<ObjectId> {
    let parent: HashMap<ObjectId, Option<ObjectId>> = folders.iter().map(|g| (g.id, g.parent)).collect();
    let chain = |feature: &u64| -> Vec<ObjectId> {
        let mut out = Vec::new();
        let mut at = folders.iter().find(|g| g.features.contains(feature)).map(|g| g.id);
        while let Some(id) = at {
            if out.contains(&id) || out.len() > DEPTH_MAX {
                break;
            }
            out.push(id);
            at = parent.get(&id).copied().flatten();
        }
        out
    };
    let mut chains = features.iter().map(chain);
    let first = chains.next()?;
    let rest: Vec<Vec<ObjectId>> = chains.collect();
    first.into_iter().find(|id| rest.iter().all(|c| c.contains(id)))
}

/// A new folder of `features` in `parent`, folded, with its name to type at `at` (Group Features
/// in a feature's menu, `timeline::feature_items`).
pub(crate) fn group(app: &mut SolveApp, features: &[u64], parent: Option<ObjectId>, at: egui::Pos2) -> Option<ObjectId> {
    let made = app.run("timeline.group", json!({ "features": features, "parent": parent })).ok()?;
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
    use crate::ui_kit::Item;
    let mut items = vec![
        Item::action("fold", if folder.open { "Fold Features" } else { "Show Each Feature" }, "list"),
        Item::action("rename", "Rename", "rename"),
    ];
    items.extend(crate::timeline::edit_holes_item(app, folder.id));
    let mut ungroup = Item::action("ungroup", "Ungroup", "feature_group");
    ungroup.tip = Some("Keep its features and folders in the history".into());
    items.extend([
        ungroup,
        Item::sep(),
        Item::action("select", "Select Features", "select"),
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
                app.tree.picked_joints.clear();
                app.tree.picked_timeline_groups.clear();
                let _ = app.run("select.set", json!({"items":items}));
            }
            "roll" => {
                let end = view.index(folder.end);
                let position = if end >= app.session.doc.features.len() { json!({}) } else { json!({"position":end}) };
                let _ = app.run_heavy("timeline.roll_to", position);
            }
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

    fn folder(id: u64, parent: Option<u64>, features: &[u64]) -> TimelineGroup {
        let (id, parent) = (ObjectId::numbered(id), parent.map(ObjectId::numbered));
        TimelineGroup { id, name: format!("F{id}"), parent, features: features.to_vec(), joints: Vec::new() }
    }

    fn span(id: u64, start: usize, end: usize, children: Vec<Span>) -> Span {
        Span { id: ObjectId::numbered(id), start, end, joints: 0, children }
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
        assert_eq!(group_parent(&folders, &[3, 4]), Some(ObjectId::numbered(2)));
        assert_eq!(group_parent(&folders, &[2, 3]), Some(ObjectId::numbered(1)));
        assert_eq!(group_parent(&folders, &[4, 9]), None);
        assert_eq!(group_parent(&folders, &[5]), None);
        assert_eq!(group_parent(&folders, &[]), None);
    }
}
