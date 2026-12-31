//! Which named views show which PMI (#36554): the rows under a view in the Browser, **Not in a View**
//! after them, **Show in View** in the menu of a PMI item or an annotation plane, and the view a new
//! item joins. A view only refers to its PMI: taking an item out of a view never deletes it.

use std::collections::HashSet;

use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::doc::annotations::PmiRef;

use crate::browser::{Actions, Row, Spec, is_open, node_row, toggle};
use crate::context_menu::Target;
use crate::ui_kit::Item;
use crate::{SolveApp, tr};

/// The Browser key of the **Not in a View** row.
const LOOSE: &str = "view_pmi:none";

/// Every PMI item of the design, in the order of its planes.
fn all(app: &SolveApp) -> impl Iterator<Item = PmiRef> + '_ {
    app.session.doc.annotations.planes.iter().flat_map(|p| p.pmi())
}

/// The design's PMI that no named view shows. Empty while no view keeps PMI: then there is nothing to
/// be left out of.
pub(crate) fn in_no_view(app: &SolveApp) -> Vec<PmiRef> {
    let views = &app.session.doc.named_views;
    if views.iter().all(|v| v.pmi.is_none()) {
        return Vec::new();
    }
    let kept: HashSet<&PmiRef> = views.iter().flat_map(|v| v.pmi.iter().flatten()).collect();
    all(app).filter(|item| !kept.contains(item)).collect()
}

/// The menu a PMI item's row or box opens.
pub(crate) fn target(item: &PmiRef) -> Target {
    match item {
        PmiRef::Datum { id } | PmiRef::Frame { id } => Target::Annotation { id: *id },
        PmiRef::Dimension { plane, id } => Target::PlaneDimension { plane: *plane, id: id.clone() },
    }
}

/// The view that new PMI joins: the one restored last, when it keeps PMI.
pub(crate) fn joined(app: &SolveApp) -> Option<String> {
    app.session.shown_view().filter(|v| v.pmi.is_some()).map(|v| v.name.clone())
}

/// **Show in View**: a tick per named view that shows all of `items`, and New Named View. The menu
/// stays open, so several views can be ticked one after the other. None without items.
pub(crate) fn show_in_view(app: &SolveApp, items: &[PmiRef]) -> Option<Item> {
    if items.is_empty() {
        return None;
    }
    let picks = serde_json::to_value(items).ok()?;
    let views = app.session.doc.named_views.iter().map(|view| {
        let kept: HashSet<&PmiRef> = view.pmi.iter().flatten().collect();
        let shows = items.iter().all(|item| kept.contains(item));
        let mut entry = Item::action("ui.showInView", &view.name, "perspective")
            .checked(shows)
            .keep_open(true)
            .with(json!({"view": view.name, "items": picks, "show": !shows}));
        if view.pmi.is_none() {
            entry.tip = Some(tr!("ui.view_pmi_camera_only_tip").to_string());
        }
        entry
    });
    let mut children: Vec<Item> = views.collect();
    if !children.is_empty() {
        children.push(Item::sep());
    }
    let mut new = Item::action("ui.showInNewView", "New Named View", "camera").with(json!({"items": picks}));
    new.tip = Some(tr!("ui.view_pmi_new_tip").to_string());
    children.push(new);
    Some(Item::submenu("ui.showInViews", tr!("ui.view_pmi_show_in"), "perspective", children))
}

/// The entries of a menu with **Show in View** after the first `after` of them.
pub(crate) fn with_show_in_view(app: &SolveApp, mut menu: Vec<Item>, after: usize, items: &[PmiRef]) -> Vec<Item> {
    if let Some(entry) = show_in_view(app, items) {
        menu.insert(after.min(menu.len()), entry);
    }
    menu
}

/// The menu of an item's row under view `view`.
pub(crate) fn row_items(app: &SolveApp, view: &str, item: &PmiRef) -> Vec<Item> {
    let mut menu = Vec::new();
    if in_design(app, item) {
        if let PmiRef::Datum { id } | PmiRef::Frame { id } = item {
            menu.push(Item::action("ui.editAnnotation", tr!("ui.model_gdt.edit"), "edit").with(json!({"annotation": id})));
        }
        menu.extend(show_in_view(app, std::slice::from_ref(item)));
        menu.push(Item::sep());
    }
    let mut out =
        Item::action("ui.showInView", tr!("ui.view_pmi_remove"), "eye").key("Del").with(json!({"view": view, "items": [item], "show": false}));
    out.tip = Some(tr!("ui.view_pmi_remove_tip").to_string());
    menu.push(out);
    menu
}

fn in_design(app: &SolveApp, item: &PmiRef) -> bool {
    let annotations = &app.session.doc.annotations;
    match item {
        PmiRef::Datum { id } => annotations.datum(*id).is_some(),
        PmiRef::Frame { id } => annotations.frame(*id).is_some(),
        PmiRef::Dimension { plane, id } => annotations.plane(*plane).is_some_and(|p| p.sketch.constraints.iter().any(|c| c.id == *id)),
    }
}

/// Whether view `view` still lists `item`.
pub(crate) fn listed(app: &SolveApp, view: &str, item: &PmiRef) -> bool {
    app.session.doc.named_views.iter().any(|v| v.name == view && v.pmi.as_ref().is_some_and(|kept| kept.contains(item)))
}

/// `ui.showInView`: shows `items` in view `view` or takes them out of it, and says so.
pub(crate) fn set(app: &mut SolveApp, params: &Value) {
    let (Some(view), Some(show)) = (params["view"].as_str(), params["show"].as_bool()) else { return };
    let first = app.session.doc.named_views.iter().any(|v| v.name == view && v.pmi.is_none());
    let command = if show { "view.pmi.add" } else { "view.pmi.remove" };
    match app.run(command, json!({"views": [view], "items": params["items"]})) {
        Err(why) => app.set_status(why, true),
        // It runs once the design is rebuilt, and the status line says so.
        Ok(reply) if reply["waiting_for_rebuild"] == true => {}
        Ok(_) => {
            let said = match (show, first) {
                (true, true) => tr!("ui.view_pmi_first", view = view),
                (true, false) => tr!("ui.view_pmi_added", view = view),
                (false, _) => tr!("ui.view_pmi_removed", view = view),
            };
            app.set_localized_status(said, false);
        }
    }
}

/// `ui.showInNewView`: keeps the camera as a new named view that shows `items`, one undo step.
pub(crate) fn new_view(app: &mut SolveApp, params: &Value) {
    let Ok(camera) = serde_json::to_value(app.cam.captured()) else { return };
    let Ok(saved) = app.run("view.save", json!({"camera": camera, "pmi": params["items"]})) else { return };
    app.tree.expanded.insert("namedviews".into());
    app.tree.collapsed.remove("namedviews");
    if let Some(view) = saved["view"].as_str() {
        app.set_localized_status(tr!("ui.view_pmi_first", view = view), false);
    }
}

/// Delete with an item's row under a view clicked last: takes it out of that view. True when it did.
pub(crate) fn remove_picked(app: &mut SolveApp) -> bool {
    let Some((view, item)) = app.tree.picked_view_pmi.take() else { return false };
    if !listed(app, &view, &item) {
        return false;
    }
    set(app, &json!({"view": view, "items": [item], "show": false}));
    true
}

/// The rows of view `view`'s PMI, under its own. A right-click asks for the item's menu there.
pub(crate) fn view_rows(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, view: &str, depth: usize, acts: &mut Actions) {
    let kept = app.session.doc.named_views.iter().find(|v| v.name == view).and_then(|v| v.pmi.clone()).unwrap_or_default();
    for item in kept {
        let picked = app.tree.picked_view_pmi.as_ref().is_some_and(|(v, i)| v == view && *i == item);
        let hit = item_row(app, rows, &format!("view_pmi:{view}"), &item, picked, depth);
        if hit.clicked {
            // Whatever else was selected lets go, so Delete takes this and only this.
            crate::browser::let_go_of_all(app);
            crate::browser::let_go_of_welds(app);
            crate::model_notes::select(app, None);
            app.tree.picked_view_pmi = Some((view.to_string(), item.clone()));
        }
        if let Some(at) = hit.menu {
            acts.menu = Some((at, Target::ViewPmi { view: view.to_string(), item }));
        }
    }
}

/// **Not in a View**: the PMI no named view shows, so nothing is forgotten.
pub(crate) fn loose_rows(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, depth: usize, acts: &mut Actions) {
    let loose = in_no_view(app);
    if loose.is_empty() || app.tree.search.on() {
        return;
    }
    let open = is_open(app, LOOSE, false);
    let r = node_row(
        rows,
        Spec { key: LOOSE, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            icon: "folder",
            label: tr!("ui.view_pmi_loose"),
            count: &loose.len().to_string(),
            tip: Some(tr!("ui.view_pmi_loose_tip")),
            ..Default::default()
        },
    );
    if r.fold || r.clicked {
        toggle(app, LOOSE, false);
    }
    if let Some(at) = r.secondary {
        acts.menu = Some((at, Target::PmiInNoView));
    }
    if !open {
        return;
    }
    for item in loose {
        if let Some(at) = item_row(app, rows, LOOSE, &item, false, depth + 1).menu {
            acts.menu = Some((at, target(&item)));
        }
    }
}

struct RowHit {
    clicked: bool,
    menu: Option<Pos2>,
}

/// One item's row, as the Annotations folder names it; a double-click opens a datum or frame in its
/// tool. An item the design no longer has says so.
fn item_row(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, under: &str, item: &PmiRef, selected: bool, depth: usize) -> RowHit {
    let (icon, key) = match item {
        PmiRef::Datum { id } => ("drawing_datum", format!("{under}/{id}")),
        PmiRef::Frame { id } => ("drawing_gdt", format!("{under}/{id}")),
        PmiRef::Dimension { plane, id } => ("dimension", format!("{under}/{plane}/{id}")),
    };
    let found = crate::model_annotations::pmi_label(app, item);
    let gone = found.is_none();
    let (label, lost) = found.unwrap_or_else(|| (tr!("ui.view_pmi_gone").to_string(), true));
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row {
            depth,
            icon,
            label: &label,
            name: true,
            selected,
            dim: gone,
            status: lost.then_some(crate::ui_kit::Status::Warning),
            ..Default::default()
        },
    );
    if r.double
        && !gone
        && let PmiRef::Datum { id } | PmiRef::Frame { id } = item
    {
        crate::model_gdt::edit(app, *id);
    }
    RowHit { clicked: r.clicked, menu: r.secondary }
}
