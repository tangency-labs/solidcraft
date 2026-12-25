//! A sketch's groups are children of their sketch, beside its patterns and projections: one row
//! per group. A click selects its members while the sketch is edited (Delete then deletes the
//! group with them), a double-click opens Group Properties, and its menu has Edit Group Contents, Ungroup
//! Group and Delete Group. A closed group is taken whole: a click on any of its curves or points
//! selects all its members, and a box selects all of them or none.

use std::collections::HashSet;

use serde_json::json;
use solidcraft_engine::Sel;

use crate::{
    SolveApp,
    browser::{Row, Spec, node_row},
    context_menu::Target,
    ui_kit::browser::{How, Rows},
};

pub(crate) fn has_groups(app: &SolveApp, sketch: u64) -> bool {
    app.session.doc.sketch(sketch).is_ok_and(|sk| !sk.groups.is_empty())
}

/// One group row of a sketch, as the Browser and the vertical feature history list it.
struct Entry {
    id: String,
    label: String,
    selected: bool,
}

/// A group's row label: its name, or "Group" and the number of its id.
pub(crate) fn label(group: &solidcraft_engine::sketch::SketchGroup) -> String {
    match &group.name {
        Some(name) => name.clone(),
        None => format!("{} {}", solidcraft_ui_text::tr("ui.group"), group.id.strip_prefix("grp").unwrap_or(&group.id)),
    }
}

/// The ids of the sketch curves in `selection`.
fn selected_curves(selection: &[Sel]) -> std::collections::HashSet<&str> {
    selection
        .iter()
        .filter_map(|s| match s {
            Sel::SketchCurve { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect()
}

/// The sketch's groups, from the stored document, as patterns are listed.
fn entries(app: &SolveApp, sketch: u64) -> Vec<Entry> {
    let Ok(sk) = app.session.doc.sketch(sketch) else { return Vec::new() };
    let active = app.session.active_sketch == Some(sketch);
    let picked: std::collections::HashSet<&str> = if active { selected_curves(&app.session.selection) } else { Default::default() };
    sk.groups
        .iter()
        .map(|group| {
            let selected = active && !group.curves.is_empty() && group.curves.iter().all(|c| picked.contains(c.as_str()));
            Entry { id: group.id.clone(), label: label(group), selected }
        })
        .collect()
}

/// A group row's events: a double-click opens the sketch (its placement's component active) and
/// Group Properties; a click selects the members while the sketch is edited, else the sketch; a
/// secondary click opens the group's menu.
fn act(
    app: &mut SolveApp,
    sketch: u64,
    occurrence: Option<(u64, &[u64])>,
    entry: Entry,
    (double, clicked, secondary): (bool, bool, Option<egui::Pos2>),
) {
    if double {
        if let Some((component, path)) = occurrence {
            let _ = app.run("component.activate", json!({"component":component,"occurrence":path.last(),"path":path}));
        }
        if app.session.active_sketch != Some(sketch) {
            app.edit_sketch(sketch);
        }
        if app.session.active_sketch == Some(sketch) {
            crate::sketch_modify_ui::edit_group(app, &entry.id);
        }
    } else if clicked {
        select(app, sketch, &entry.id);
    }
    if let Some(at) = secondary {
        crate::context_menu::open_for(app, at, Target::SketchGroup { sketch, group: entry.id });
    }
}

/// Select group `group`'s members while its sketch is edited, else the sketch.
fn select(app: &mut SolveApp, sketch: u64, group: &str) {
    if app.session.active_sketch == Some(sketch) {
        select_members(app, group);
    } else {
        crate::browser::let_go_of_picks(app);
        let _ = app.run("select.set", json!({ "items": [Sel::Feature { id: sketch }] }));
    }
}

/// Select every member of group `group` of the sketch being edited (Select Group, a click on its
/// glyph). Delete then deletes them, and with them the group and its axis.
pub(crate) fn select_members(app: &mut SolveApp, group: &str) {
    if let Some(members) = members(app, group) {
        crate::browser::let_go_of_picks(app);
        let _ = app.run("select.set", json!({"items":members}));
    }
}

/// The member curves of group `group` of the sketch being edited, as selection items.
fn members(app: &SolveApp, group: &str) -> Option<Vec<Sel>> {
    let sketch = app.session.active_sketch?;
    let sk = app.session.doc.sketch(sketch).ok()?;
    Some(sk.groups.iter().find(|b| b.id == group)?.curves.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect())
}

/// A Shift range (`how`) over one kind of a sketch's child rows (groups, projections or
/// patterns) while the sketch is edited: what every row in the range selects, in place of the
/// clicked row's alone, added to the selection with Cmd/Ctrl. `rows` pairs each row's key with
/// what it selects. Whether it was such a range (else the row's click acts as before).
pub(crate) fn select_range(app: &mut SolveApp, sketch: u64, how: Option<&How>, rows: &[(String, Vec<Sel>)]) -> bool {
    let Some(How::Range(ids) | How::RangeAdd(ids)) = how else { return false };
    if app.session.active_sketch != Some(sketch) {
        return false;
    }
    let items: Vec<Sel> =
        rows.iter().filter(|(key, _)| ids.contains(&crate::browser::node_id(key))).flat_map(|(_, items)| items.iter().cloned()).collect();
    let add = matches!(how, Some(How::RangeAdd(_)));
    if !add {
        crate::browser::let_go_of_picks(app);
    }
    let _ = app.run("select.set", json!({"items": items, "add": add}));
    true
}

/// A member curve of group `group` in the sketch being edited, as a selection item.
pub(crate) fn a_member(app: &SolveApp, group: &str) -> Option<Sel> {
    let sketch = app.session.active_sketch?;
    let sk = app.session.doc.sketch(sketch).ok()?;
    let id = sk.groups.iter().find(|b| b.id == group)?.curves.first()?.clone();
    Some(Sel::SketchCurve { id, sketch: None })
}

/// The part of a sketch's child row key that tells its placements apart: the occurrence path.
pub(crate) fn placement_key(occurrence: Option<(u64, &[u64])>) -> String {
    occurrence.map(|(_, path)| path.iter().map(u64::to_string).collect::<Vec<_>>().join("/")).unwrap_or_default()
}

/// The groups under their sketch in the Browser. `dim`: the sketch is hidden (or a placement
/// above it), so its groups fade with it.
pub(crate) fn browser_rows(app: &mut SolveApp, rows: &mut Rows<'_>, sketch: u64, depth: usize, occurrence: Option<(u64, &[u64])>, dim: bool) {
    let entries = entries(app, sketch);
    let key = |entry: &Entry| format!("group:{sketch}:{}:{}", placement_key(occurrence), entry.id);
    let range: Vec<(String, Vec<Sel>)> = entries.iter().map(|e| (key(e), members(app, &e.id).unwrap_or_default())).collect();
    for entry in entries {
        let key = key(&entry);
        let hit = node_row(
            rows,
            Spec { key: &key, item: true, class: crate::browser::class::SKETCH_GROUP, ..Default::default() },
            Row { depth, icon: "c_group", label: &entry.label, name: true, selected: entry.selected, dim, ..Default::default() },
        );
        if let Some(rect) = hit.rect {
            crate::scenario::publish_handle(&format!("browser:sketch-group:{sketch}:{}", entry.id), rect.center());
        }
        let ranged = hit.clicked && !hit.double && select_range(app, sketch, hit.how.as_ref(), &range);
        act(app, sketch, occurrence, entry, (hit.double, hit.clicked && !ranged, hit.secondary));
    }
}

/// The groups under their sketch in the vertical feature history.
pub(crate) fn rows(app: &mut SolveApp, ui: &mut egui::Ui, sketch: u64, depth: usize, scope: &str, occurrence: Option<(u64, &[u64])>, dim: bool) {
    for entry in entries(app, sketch) {
        let response = crate::ui_kit::tree_row(
            ui,
            ui.scope_id().with(("sketch_group", sketch, &entry.id)),
            &Row { depth, icon: "c_group", label: &entry.label, name: true, selected: entry.selected, dim, ..Default::default() },
        );
        if let Some(rect) = response.rect {
            crate::scenario::publish_handle(&format!("{scope}:sketch-group:{sketch}:{}", entry.id), rect.center());
        }
        act(app, sketch, occurrence, entry, (response.double, response.clicked, response.secondary));
    }
}

/// Open group `group` of the sketch being edited to edit its contents in place (Edit Group Contents).
/// The constraints it held that no longer hold where it is, and were removed, are named.
pub(crate) fn edit_contents(app: &mut SolveApp, group: &str) {
    match app.run("sketch.group.open", json!({"group": group})) {
        Ok(reply) => {
            let _ = app.run("select.clear", json!({}));
            notice(app, group, &reply["dropped"], "ui.group_open_dropped_one", "ui.group_open_dropped_other");
        }
        Err(error) => app.set_status(error, true),
    }
}

/// Close the group open for editing its contents (Close Group). The curves that could not join
/// it are named.
pub(crate) fn close_contents(app: &mut SolveApp, group: &str) {
    let name = group_label(app, group);
    match app.run("sketch.group.close", json!({"group": group})) {
        Ok(reply) => notice_named(app, &name, &reply["left_out"], "ui.group_close_left_out_one", "ui.group_close_left_out_other"),
        Err(error) => app.set_status(error, true),
    }
}

/// Group `group`'s label in the sketch being edited.
fn group_label(app: &SolveApp, group: &str) -> String {
    app.session
        .active_sketch
        .and_then(|id| app.session.doc.sketch(id).ok())
        .and_then(|sk| sk.groups.iter().find(|b| b.id == group).map(label))
        .unwrap_or_else(|| group.to_string())
}

/// A status message naming the ids in `ids` (a reply's list), when there are any.
fn notice(app: &mut SolveApp, group: &str, ids: &serde_json::Value, one: &str, other: &str) {
    let name = group_label(app, group);
    notice_named(app, &name, ids, one, other);
}

fn notice_named(app: &mut SolveApp, name: &str, ids: &serde_json::Value, one: &str, other: &str) {
    let ids: Vec<&str> = ids.as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).collect();
    if ids.is_empty() {
        return;
    }
    let text = solidcraft_ui_text::format(
        if ids.len() == 1 { one } else { other },
        &[("name", name), ("count", &ids.len().to_string()), ("ids", &ids.join(", "))],
    );
    app.set_status(text, false);
}

/// The closed group of the sketch being edited that the picked curve or point `sel` belongs to.
fn closed_group_of<'a>(sk: &'a solidcraft_engine::sketch::Sketch, sel: &Sel) -> Option<&'a solidcraft_engine::sketch::SketchGroup> {
    match sel {
        Sel::SketchCurve { id, sketch: None } | Sel::SketchPoint { id } | Sel::SketchMidpoint { id } => sk.closed_group_with(id),
        _ => None,
    }
}

/// The member curves of `group`, as a selection.
fn member_sels(group: &solidcraft_engine::sketch::SketchGroup) -> impl Iterator<Item = Sel> + '_ {
    group.curves.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None })
}

/// `items` (what a click picks) with each curve or point of a closed group of the sketch being
/// edited put in place of all the group's members: a click takes a group whole, never one of its
/// members. A group open for editing its contents is not taken whole.
pub(crate) fn whole_groups(session: &solidcraft_engine::Session, items: Vec<Sel>) -> Vec<Sel> {
    let Some(sk) = session.active_sketch.and_then(|id| session.doc.sketch(id).ok()) else { return items };
    if sk.groups.iter().all(|b| b.is_open()) {
        return items;
    }
    let mut taken = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for sel in items {
        match closed_group_of(sk, &sel) {
            Some(group) => {
                if taken.insert(group.id.as_str()) {
                    out.extend(member_sels(group));
                }
            }
            None => out.push(sel),
        }
    }
    out
}

/// What a box over the sketch being edited takes (`items`), with the closed groups taken whole or
/// not at all: a window or a lasso (`crossing` false) takes a group when it takes every one of
/// its shown curves, a crossing box when it takes any of its curves or points.
pub(crate) fn box_groups(session: &solidcraft_engine::Session, items: Vec<Sel>, crossing: bool) -> Vec<Sel> {
    let Some(sk) = session.active_sketch.and_then(|id| session.doc.sketch(id).ok()) else { return items };
    if sk.groups.iter().all(|b| b.is_open()) {
        return items;
    }
    let curves: HashSet<&str> = items
        .iter()
        .filter_map(|s| match s {
            Sel::SketchCurve { id, sketch: None } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut touched: HashSet<&str> = HashSet::new();
    let mut out: Vec<Sel> = Vec::with_capacity(items.len());
    for sel in &items {
        match closed_group_of(sk, sel) {
            Some(group) => {
                touched.insert(group.id.as_str());
            }
            None => out.push(sel.clone()),
        }
    }
    let index: std::collections::HashMap<&str, usize> = sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let visible = solidcraft_engine::view::sketch_curves_visible(sk);
    for group in sk.groups.iter().filter(|b| touched.contains(b.id.as_str())) {
        let shown = |id: &String| index.get(id.as_str()).is_some_and(|i| visible.get(*i).copied().unwrap_or(false));
        if crossing || group.curves.iter().filter(|id| shown(id)).all(|id| curves.contains(id.as_str())) {
            out.extend(member_sels(group));
        }
    }
    out
}

/// The label of the group open in the sketch being edited, and its id.
pub(crate) fn open_group(app: &SolveApp) -> Option<(String, String)> {
    let sk = app.session.active_sketch.and_then(|id| app.session.doc.sketch(id).ok())?;
    sk.open_group_now().map(|b| (label(b), b.id.clone()))
}
