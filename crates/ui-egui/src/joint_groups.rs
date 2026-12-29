//! Rigid groups as one entry (#9979, #10553): the joints one Rigid Group made show as a single row
//! or chip wherever joints are listed, and are picked, hidden, suppressed, renamed, edited and
//! deleted together. In a list, the first of a group's joints in it stands for the group.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::joints::Joint;

use crate::SolveApp;
use crate::ui_kit::{Status, StatusTip};

/// Rows name no more parts of a group than this; its tooltip has their count.
const PARTS_NAMED: usize = 8;

/// What the row of a joint shows and acts on: the joint, or the whole group it stands for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    /// The group's id; `None` for a joint of its own.
    pub group: Option<u64>,
    pub name: String,
    /// The joints it acts on.
    pub joints: Vec<u64>,
    pub suppressed: bool,
    /// How many parts a group holds together, and their names (the first few of many).
    pub count: usize,
    pub parts: String,
}

/// The entry joint `id` belongs to. `None` for a joint the design no longer has.
pub(crate) fn entry(doc: &Document, id: u64) -> Option<Entry> {
    let a = &doc.assembly;
    let Some(group) = a.joint_group_of(id) else {
        let j = a.joints.iter().find(|j| j.id == id)?;
        return Some(Entry { group: None, name: j.name.clone(), joints: vec![id], suppressed: j.suppressed, count: 2, parts: String::new() });
    };
    let joints = a.joints_of_group(group);
    let parts = a.parts_of_group(group);
    let names: Vec<&str> = parts.iter().take(PARTS_NAMED).filter_map(|part| part_name(doc, *part)).collect();
    let more = if parts.len() > PARTS_NAMED { " …" } else { "" };
    Some(Entry {
        group: Some(group.id),
        name: group.name.clone(),
        suppressed: joints.iter().all(|j| j.suppressed),
        joints: joints.iter().map(|j| j.id).collect(),
        count: parts.len(),
        parts: format!("{}{more}", names.join(" – ")),
    })
}

/// A part's name: its placement's, or the design's own for the design's own bodies.
fn part_name(doc: &Document, part: u64) -> Option<&str> {
    if part == 0 { Some(doc.name.as_str()) } else { doc.occurrences.iter().find(|o| o.id == part).map(|o| o.name.as_str()) }
}

/// The joints that are picked, hidden and deleted with joint `id`: its group's, or it alone.
pub(crate) fn members(doc: &Document, id: u64) -> Vec<u64> {
    let a = &doc.assembly;
    a.joint_group_of(id).map_or_else(|| vec![id], |group| a.joints_of_group(group).iter().map(|j| j.id).collect())
}

/// Leaves one row for each group in a list of joints: that of its first joint there.
pub(crate) fn one_row_each<T>(doc: &Document, rows: &mut Vec<T>, id: impl Fn(&T) -> u64) {
    let groups = doc.assembly.joint_group_index();
    if groups.is_empty() {
        return;
    }
    let mut seen = BTreeSet::new();
    rows.retain(|row| groups.get(&id(row)).is_none_or(|group| seen.insert(group.id)));
}

/// Whether what is picked is joint `id`'s entry and no other joint.
pub(crate) fn picked_alone(app: &SolveApp, id: u64) -> bool {
    let picked = &app.tree.picked_joints;
    if picked.len() <= 1 {
        return picked.as_slice() == [id] && members(&app.session.doc, id).len() == 1;
    }
    let wanted: BTreeSet<u64> = members(&app.session.doc, id).into_iter().collect();
    picked.iter().copied().collect::<BTreeSet<u64>>() == wanted
}

/// The one entry picked, as the joint that stands for it.
pub(crate) fn only_pick(app: &SolveApp) -> Option<u64> {
    let first = *app.tree.picked_joints.first()?;
    picked_alone(app, first).then_some(first)
}

impl Entry {
    /// Whether any of its joints shows its symbol.
    pub(crate) fn visible(&self, app: &SolveApp) -> bool {
        self.joints.iter().any(|j| app.session.joint_visible(*j))
    }

    /// Whether any of its joints is picked.
    pub(crate) fn picked(&self, app: &SolveApp) -> bool {
        self.joints.iter().any(|j| app.tree.picked_joints.contains(j))
    }

    /// Its icon and tooltip: a group's own, or those `joint` has.
    pub(crate) fn look(&self, joint: impl FnOnce() -> (&'static str, String)) -> (&'static str, String) {
        if self.group.is_some() { ("rigid_group", tr!("joint.rigid_group_tip", count = &self.count.to_string()).to_string()) } else { joint() }
    }

    /// Its mark and the tooltip that explains it: the worst of a group's joints. `label` and `kind`
    /// are how the row words a joint of its own.
    pub(crate) fn status(&self, app: &SolveApp, label: &str, kind: &str, tail: &str) -> (Option<Status>, Option<StatusTip>) {
        match self.joints.as_slice() {
            [id] if self.group.is_none() => (
                crate::dialogs_assembly::joint_status(app, *id, self.suppressed),
                crate::dialogs_assembly::joint_status_tip(app, *id, label, kind, tail),
            ),
            all => crate::dialogs_assembly::worst_joint_status(app, all),
        }
    }

    /// The command that suppresses it, or brings it back.
    pub(crate) fn suppress(&self) -> (&'static str, Value) {
        match (self.group, self.joints.first()) {
            (Some(group), _) => ("joint.edit_rigid_group", json!({ "group": group, "suppressed": !self.suppressed })),
            (None, joint) => ("joint.edit", json!({ "joint": joint, "suppressed": !self.suppressed })),
        }
    }

    /// The command that names it `name`.
    pub(crate) fn rename(&self, name: &str) -> (&'static str, Value) {
        match (self.group, self.joints.first()) {
            (Some(group), _) => ("joint.edit_rigid_group", json!({ "group": group, "name": name })),
            (None, joint) => ("joint.edit", json!({ "joint": joint, "name": name })),
        }
    }
}

/// The placements a group holds together, each as its path from the root, the one the others are
/// joined to first. A side on the design's own bodies has an empty path.
pub(crate) fn placements(doc: &Document, group: u64) -> Vec<(u64, Vec<u64>)> {
    let Some(group) = doc.assembly.joint_groups.iter().find(|g| g.id == group) else { return Vec::new() };
    let mut seen = BTreeSet::new();
    let sides = |j: &Joint| [j.a.clone(), j.b.clone()];
    doc.assembly
        .joints_of_group(group)
        .into_iter()
        .flat_map(sides)
        .filter(|side| seen.insert(side.part()))
        .map(|side| {
            let mut path = if side.occurrence == 0 { Vec::new() } else { doc.occurrence_path(side.occurrence).unwrap_or_default() };
            if !path.is_empty() {
                path.extend(side.inside.iter().copied());
            }
            (side.part(), path)
        })
        .collect()
}

/// Every body the parts of a group have, each once: what the view lights for it.
pub(crate) fn bodies(app: &SolveApp, group: u64) -> BTreeSet<String> {
    let paths = placements(&app.session.doc, group).into_iter().map(|(_, path)| path).filter(|path| !path.is_empty());
    paths.filter_map(|path| app.session.occurrence_bodies_shared(&path, true).ok()).flat_map(|bodies| bodies.to_vec()).collect()
}
