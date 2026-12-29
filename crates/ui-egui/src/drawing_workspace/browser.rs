//! Drawing objects presented through the shared Browser.
use egui::Id;
use solidcraft_engine::doc::drawing::{
    Drawing, Sheet, table,
    view::{ResolvedView, View, ViewKind},
};
use solidcraft_engine::doc::drawing_view::{HiddenBody, Shows};
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::geom::{PlaneGeom, drawing_view::NamedView};
use solidcraft_theme::Tokens;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::SolveApp;
use crate::browser::Actions;
use crate::ui_kit::{
    self, Mark, MenuAnchor, Row, Text,
    browser::{Dragged, Drops, Event, Node, NodeMenu, Payload, RowOut, Rows, Source, Zone, order_before},
};

use super::view_bodies::{self, Listed, ReadFrom, Row as ListRow};
use super::{MenuRow, active_sheet, edit_object, open_sheet_menu, page_for, select_sheet};

/// What a drag of a sheet's row carries: the drawing and the sheet.
#[derive(Clone, Copy, Debug)]
struct SheetDrag {
    drawing: u64,
    sheet: u64,
}

/// What an eye under a view's Bodies row stands for (#30220).
#[derive(Clone, Debug)]
enum Shown {
    /// A component of the view's source, by its occurrence path.
    Component(Vec<u64>),
    /// A body, by its occurrence path and its definition's name.
    Body(Vec<u64>, String),
}

/// An eye clicked, or set by a drag over the eyes, this frame: the view, what it stands for, and what it now asks for.
#[derive(Clone, Debug)]
struct Eye {
    view: u64,
    shown: Shown,
    visible: bool,
}

pub(crate) fn show(app: &mut SolveApp, rows: &mut Rows<'_>, acts: &mut Actions) {
    let t = Tokens::get();
    rows.ui().add_space(t.space_4);
    picker(app, rows.ui());
    if let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() {
        let key = format!("drawing:browser:{}", encode(drawing.id));
        // The eyes clicked or dragged this frame, run once the rows are drawn (#30220).
        let mut eyes: Vec<Eye> = Vec::new();
        // A sheet dropped on the drawing's row goes last, as an item dropped on a folder's row does.
        let accept = |dragged: &Dragged, zone: Zone| zone == Zone::Into && takes(app, &drawing, dragged, None);
        let node = Node {
            key: &key,
            row: Row { icon: "ws_drawing", label: &drawing.name, name: true, ..Row::default() },
            drops: Drops { before: false, into: true },
            menu: NodeMenu::Host,
            accept: Some(&accept),
            ..Node::default()
        };
        let (open, events) = branch(app, rows, node, true);
        for event in events {
            match event {
                Event::Menu { at, .. } => open_sheet_menu(app, drawing.id, MenuRow::Drawing, MenuAnchor::Point(at)),
                Event::Move { source, data, .. } => drop_sheet(acts, &drawing, source, data.as_ref(), None),
                _ => {}
            }
        }
        if open {
            let active = active_sheet(app);
            for sheet in &drawing.sheets {
                show_sheet(app, rows, acts, &drawing, sheet, active == Some(sheet.id), &mut eyes);
            }
        }
        set_eyes(app, eyes);
    } else {
        crate::ui_kit::text(rows.ui(), app.tr_label("No drawing objects"), Text::Note("drawing_objects"));
    }

    let label = app.tr_label("Source design").to_string();
    let source =
        Node { key: "drawing:browser:source", row: Row { icon: "ws_design", label: &label, name: true, ..Row::default() }, ..Node::default() };
    if branch(app, rows, source, false).0 {
        let name = app.session.doc.name.clone();
        let shown = crate::i18n::tr_design_name(&name);
        let node = row(
            rows,
            Node {
                key: "drawing:browser:source-design",
                row: Row { depth: 1, icon: "ws_design", label: &name, name: true, shown: Some(&shown), ..Row::default() },
                ..Node::default()
            },
        );
        if node.clicked || node.double {
            app.start("document.metadata");
        }
    }
    rows.ui().add_space(t.space_4);
}

/// The design's drawings as a drop-down above the tree, once it has one: the open drawing's
/// name (New drawing… while the setup page shows), listing every drawing to open in its place,
/// and New drawing… to make another from the setup page.
fn picker(app: &mut SolveApp, ui: &mut egui::Ui) {
    if app.session.doc.drawings.is_empty() {
        return;
    }
    let t = Tokens::get();
    let drawings: Vec<(u64, String)> = app.session.doc.drawings.iter().map(|d| (d.id, d.name.clone())).collect();
    let open = app.session.open_drawing;
    let new = app.tr_label("ui.drawing_picker.new").to_string();
    let current = drawings.iter().find(|(id, _)| Some(*id) == open).map_or(new.as_str(), |(_, name)| name.as_str()).to_string();
    let mut picked = None;
    let mut make = false;
    let combo = ui
        .horizontal(|ui| {
            ui.add_space(t.space_8);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            crate::ui_kit::dropdown_menu(ui, "drawing_picker", &current, |ui| {
                for (id, name) in &drawings {
                    let key = encode(*id);
                    let choice = crate::ui_kit::list_picker(ui, &key, name, open == Some(*id));
                    crate::scenario::publish_target(&format!("drawing:picker:{key}"), choice.rect);
                    if choice.clicked() {
                        picked = Some(*id);
                    }
                }
                ui.separator();
                let choice = crate::ui_kit::list_picker(ui, "new", &new, false);
                crate::scenario::publish_target("drawing:picker:new", choice.rect);
                make |= choice.clicked();
            })
        })
        .inner;
    crate::scenario::publish_target("drawing:picker", combo.rect);
    ui.add_space(t.space_4);
    if let Some(id) = picked {
        super::open_drawing(app, id);
    } else if make {
        super::new_drawing(app);
    }
}

/// Whether `object` of `drawing` is part of the selection: its row is drawn selected, as a
/// selected body's is in the design's browser.
fn picked(app: &SolveApp, drawing: &Drawing, object: u64) -> bool {
    app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::Drawing { drawing: d, object: o } if *d == drawing.id && *o == object))
}

/// The row of something on a sheet takes the clicks its place on the sheet takes: a click
/// selects it (Shift and Ctrl add and toggle, as in the model), and a right-click opens the
/// sheet's menu on it. A double-click is the caller's: it opens the object's options.
fn object_clicks(app: &mut SolveApp, rows: &mut Rows<'_>, drawing: &Drawing, sheet: u64, object: u64, hit: &RowOut) {
    if !drawing.has_object(object) {
        return;
    }
    let sel = solidcraft_engine::Sel::Drawing { drawing: drawing.id, object };
    let held = crate::tool_modifiers::Held::from_modifiers(rows.ui().input(|input| input.modifiers));
    if let Some(at) = hit.secondary {
        select_sheet(app, sheet);
        crate::context_menu::open_on_sheet(app, at, held, Some(sel));
    } else if hit.clicked && !hit.double {
        select_sheet(app, sheet);
        let (add, toggle) = crate::tool_modifiers::selection_click(held, app.preferences.selection_shift_add_only);
        crate::viewport::select(app, Some(sel), add, toggle);
    }
}

/// Draw `node`, its id made from its key.
fn row(rows: &mut Rows<'_>, node: Node<'_>) -> RowOut {
    let (key, publish) = (node.key, matches!(node.menu, NodeMenu::Host));
    let result = rows.row(Node { id: crate::browser::node_id(key), ..node });
    if publish
        && result.widget.is_some()
        && let Some(rect) = result.rect
    {
        crate::scenario::publish_target(key, rect);
    }
    result
}

fn fold_id(app: &SolveApp, rows: &mut Rows<'_>, key: &str) -> Id {
    rows.ui().make_persistent_id((app.session.uid, key))
}

/// A folding row: whether it is open, and its other events.
fn branch(app: &SolveApp, rows: &mut Rows<'_>, mut node: Node<'_>, default_open: bool) -> (bool, Vec<Event>) {
    let id = fold_id(app, rows, node.key);
    let mut open = rows.ui().data(|data| data.get_temp::<bool>(id)).unwrap_or(default_open);
    node.row.fold = Some(open);
    let mut events = Vec::new();
    for event in row(rows, node).events {
        if let Event::Fold { open: next, .. } = event {
            rows.ui().data_mut(|data| data.insert_temp(id, next));
            open = next;
        } else {
            events.push(event);
        }
    }
    (open, events)
}

fn show_sheet(app: &mut SolveApp, rows: &mut Rows<'_>, acts: &mut Actions, drawing: &Drawing, sheet: &Sheet, selected: bool, eyes: &mut Vec<Eye>) {
    let key = format!("drawing:browser:sheet:{}", encode(sheet.id));
    let id = fold_id(app, rows, &key);
    let mut open = rows.ui().data(|data| data.get_temp::<bool>(id)).unwrap_or(selected);
    let given = crate::i18n::default_sheet_name(&sheet.name);
    // A sheet dropped on this row goes just before this sheet.
    let before = Some(sheet.id);
    let accept = |dragged: &Dragged, zone: Zone| zone == Zone::Before && takes(app, drawing, dragged, before);
    let hit = row(
        rows,
        Node {
            key: &key,
            row: Row {
                depth: 1,
                fold: Some(open),
                icon: "ws_drawing",
                label: given.as_deref().unwrap_or(&sheet.name),
                name: given.is_none(),
                selected,
                mark: if selected { Mark::Here } else { Mark::None },
                ..Row::default()
            },
            drag: Some(crate::browser::DRAG_SHEETS),
            drops: Drops { before: true, into: false },
            menu: NodeMenu::Host,
            accept: Some(&accept),
            ..Node::default()
        },
    );
    if hit.drag_started {
        let dragged = SheetDrag { drawing: drawing.id, sheet: sheet.id };
        rows.drag_with(vec![crate::browser::node_id(&key)], Some(Payload::new(dragged)));
    }
    for event in hit.events {
        match event {
            Event::Fold { open: next, .. } => {
                open = next;
                rows.ui().data_mut(|data| data.insert_temp(id, open));
            }
            Event::Click(_) | Event::Open(_) => {
                if !app.preferences.design_sub_tab_sheets {
                    select_sheet(app, sheet.id);
                } else if let Err(error) = crate::sheet_views::open_in(app, drawing.id, sheet.id, false) {
                    app.set_status(error, true);
                }
            }
            Event::Menu { at, .. } => open_sheet_menu(app, drawing.id, MenuRow::Sheet(sheet.id), MenuAnchor::Point(at)),
            Event::Move { source, data, .. } => drop_sheet(acts, drawing, source, data.as_ref(), before),
            _ => {}
        }
    }
    if open {
        show_objects(app, rows, drawing, sheet, &key, eyes);
    }
}

/// The sheet a drag carries, when it carries one.
fn sheet_drag(data: Option<&Payload>) -> Option<&SheetDrag> {
    data?.get::<SheetDrag>()
}

/// Whether `dragged` is a sheet of this drawing, from this document, whose drop before the sheet
/// `before` (last without one) changes the order.
fn takes(app: &SolveApp, drawing: &Drawing, dragged: &Dragged, before: Option<u64>) -> bool {
    crate::browser::same_document(app, dragged)
        && sheet_drag(dragged.data.as_ref()).is_some_and(|drag| drag.drawing == drawing.id && moved_order(drawing, drag.sheet, before).is_some())
}

/// A sheet dropped on a row (its drop rule took it): the new order goes with the Browser's other
/// drops, run once the frame is drawn.
fn drop_sheet(acts: &mut Actions, drawing: &Drawing, source: Source, data: Option<&Payload>, before: Option<u64>) {
    if let Some(order) = sheet_drag(data).and_then(|drag| moved_order(drawing, drag.sheet, before)) {
        acts.drop_sheets(source, order);
    }
}

/// The drawing's sheet ids with `sheet` moved to just before `before` (last without one), when
/// the drawing has that sheet and the order changes.
fn moved_order(drawing: &Drawing, sheet: u64, before: Option<u64>) -> Option<Vec<u64>> {
    let order: Vec<u64> = drawing.sheets.iter().map(|s| s.id).collect();
    let moved = order_before(&order, &[sheet], before.as_ref());
    (order.contains(&sheet) && moved != order).then_some(moved)
}

fn show_objects(app: &mut SolveApp, rows: &mut Rows<'_>, drawing: &Drawing, sheet: &Sheet, key: &str, eyes: &mut Vec<Eye>) {
    for (kind, label, icon, present) in [
        ("paper", "ui.drawing_browser_sheet_border", "", true),
        ("border", "ui.drawing_browser_drawing_border", "", sheet.border.is_some()),
        ("title-block", "ui.drawing_browser_title_block", "drawing_edit_table", sheet.title_block.is_some()),
    ] {
        if present {
            let label = app.tr_by_id(label).to_string();
            row(
                rows,
                Node { key: &format!("{key}:{kind}"), row: Row { depth: 2, label: &label, icon, name: true, ..Row::default() }, ..Node::default() },
            );
        }
    }

    show_views(app, rows, drawing, sheet.id, key, eyes);
    let objects = drawing.on_sheet(sheet.id);
    for (kind, icon, ids) in [
        ("table", "drawing_edit_table", objects.tables),
        ("dimension", "dimension", objects.dimensions),
        ("balloon", "", objects.balloons),
        ("note", "", objects.notes),
        ("image", "", objects.images),
        ("revision_tag", "", objects.tags),
    ] {
        for (index, object) in ids.into_iter().enumerate() {
            let table_kind = (kind == "table").then(|| drawing.tables.by_id(object)).flatten().map(|table| &table.kind);
            let label = match table_kind {
                Some(table::Kind::PartsList(_)) => tr!(app, "ui.drawing_browser_parts_list").to_string(),
                Some(table::Kind::Revision) => tr!(app, "ui.drawing_browser_revision_table").to_string(),
                None => solidcraft_ui_text::format(&format!("ui.drawing_browser_{kind}"), &[("number", &(index + 1).to_string())]),
            };
            let editor = matches!(kind, "table" | "dimension" | "note" | "balloon" | "revision_tag").then(|| page_for(drawing, object)).flatten();
            let hit = row(
                rows,
                Node {
                    key: &format!("{key}:{kind}:{}", encode(object)),
                    row: Row { depth: 2, label: &label, icon, name: true, selected: picked(app, drawing, object), ..Row::default() },
                    menu: NodeMenu::Host,
                    ..Node::default()
                },
            );
            object_clicks(app, rows, drawing, sheet.id, object, &hit);
            if let Some(editor) = editor
                && hit.events.iter().any(|event| matches!(event, Event::Open(_)))
            {
                select_sheet(app, sheet.id);
                edit_object(app, editor, object);
            }
        }
    }
}

fn show_views(app: &mut SolveApp, rows: &mut Rows<'_>, drawing: &Drawing, sheet: u64, key: &str, eyes: &mut Vec<Eye>) {
    let mut children: HashMap<Option<u64>, Vec<(usize, &View)>> = HashMap::new();
    for (index, view) in drawing.views.iter().filter(|view| view.sheet == sheet).enumerate() {
        children.entry(view.kind.parent()).or_default().push((index + 1, view));
    }
    let mut stack = Vec::new();
    if let Some(roots) = children.remove(&None) {
        stack.extend(roots.into_iter().rev().map(|(number, view)| (2, number, view)));
    }
    while let Some((depth, number, view)) = stack.pop() {
        let key = format!("{key}:view:{}", encode(view.id));
        let id = fold_id(app, rows, &key);
        let nested = children.remove(&Some(view.id));
        // A flat pattern view draws one body's flat and has no list of bodies, so no Bodies row (#30220).
        let resolved = drawing.resolve_view(view.id).ok();
        let has_bodies = resolved.as_ref().is_some_and(|settings| settings.flat.is_none());
        let open = rows.ui().data(|data| data.get_temp::<bool>(id)).unwrap_or(nested.is_some());
        let label = view_name(app, drawing, view, number);
        let hit = row(
            rows,
            Node {
                key: &key,
                row: Row {
                    depth,
                    fold: (nested.is_some() || has_bodies).then_some(open),
                    icon: "drawing_base_view",
                    label: &label,
                    name: true,
                    selected: picked(app, drawing, view.id),
                    ..Row::default()
                },
                menu: NodeMenu::Host,
                ..Node::default()
            },
        );
        if let Some(at) = hit.fold_at {
            crate::scenario::publish_handle(&format!("fold:{key}"), at);
        }
        object_clicks(app, rows, drawing, sheet, view.id, &hit);
        let mut open = open;
        for event in hit.events {
            match event {
                Event::Open(_) => {
                    select_sheet(app, sheet);
                    edit_object(app, "view", view.id);
                }
                Event::Fold { open: next, .. } => {
                    open = next;
                    rows.ui().data_mut(|data| data.insert_temp(id, open));
                }
                _ => {}
            }
        }
        if open
            && has_bodies
            && let Some(settings) = &resolved
        {
            show_view_bodies(app, rows, view.id, settings, &key, depth + 1, eyes);
        }
        if open && let Some(nested) = nested {
            stack.extend(nested.into_iter().rev().map(|(number, view)| ((depth + 1).min(5), number, view)));
        }
    }
}

/// The Bodies row under view `view`'s row (#30220), folded at first. When open, it lists the components and bodies of
/// the view's source as Edit View lists them, each with an eye: open when the view's own lists draw it. A row is faded
/// when the view does not draw it now, so with Shows set to "As shown in the design" a body the design hides is faded
/// with its eye open. An eye's click or drag goes to `eyes`, run once the rows are drawn.
fn show_view_bodies(app: &mut SolveApp, rows: &mut Rows<'_>, view: u64, settings: &ResolvedView, view_key: &str, depth: usize, eyes: &mut Vec<Eye>) {
    let key = format!("{view_key}:bodies");
    let id = fold_id(app, rows, &key);
    let mut open = rows.ui().data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
    let label = tr!("ui.bodies").to_string();
    let hit = row(rows, Node { key: &key, row: Row { depth, fold: Some(open), icon: "folder", label: &label, ..Row::default() }, ..Node::default() });
    if let Some(at) = hit.fold_at {
        crate::scenario::publish_handle(&format!("fold:{key}"), at);
    }
    for event in hit.events {
        if let Event::Fold { open: next, .. } = event {
            open = next;
            rows.ui().data_mut(|data| data.insert_temp(id, open));
        }
    }
    if !open {
        return;
    }
    let Some(listed) = listed_bodies(app, view, settings) else { return };
    let list = view_bodies::bodies(
        app,
        &listed,
        settings.hide.value.as_deref().unwrap_or_default(),
        settings.hide_bodies.value.as_deref().unwrap_or_default(),
    );
    // What the view draws now, looked up once a frame rather than once a row: each drawn body, and each component
    // path that holds a drawn body.
    let drawn: HashSet<(&[u64], &str)> = listed.iter().filter(|l| l.drawn).map(|l| (l.path.as_slice(), l.body.as_str())).collect();
    let drawn_in: HashSet<&[u64]> = listed.iter().filter(|l| l.drawn).flat_map(|l| (1..=l.path.len()).filter_map(move |k| l.path.get(..k))).collect();
    for item in &list.rows {
        match item {
            ListRow::Component { path, label, depth: inner } => {
                let (_, any) = list.component(path);
                let lit = drawn_in.contains(path.as_slice());
                let row_key = format!("{key}:c:{}", path_key(path));
                let out = row(
                    rows,
                    Node {
                        key: &row_key,
                        row: Row {
                            depth: depth + 1 + *inner,
                            eye: Some(any),
                            icon: "component",
                            label: label.as_str(),
                            name: true,
                            dim: !lit,
                            ..Row::default()
                        },
                        ..Node::default()
                    },
                );
                if let Some(at) = out.eye_at {
                    crate::scenario::publish_handle(&format!("eye:{row_key}"), at);
                }
                for event in out.events {
                    if let Event::Eye { visible, .. } = event {
                        eyes.push(Eye { view, shown: Shown::Component(path.clone()), visible });
                    }
                }
            }
            ListRow::Body { index, depth: inner } => {
                let Some(body) = list.bodies.get(*index) else { continue };
                let lit = drawn.contains(&(body.path.as_slice(), body.body.as_str()));
                let row_key = format!("{key}:b:{}:{}", path_key(&body.path), body.body);
                let out = row(
                    rows,
                    Node {
                        key: &row_key,
                        row: Row {
                            depth: depth + 1 + *inner,
                            eye: Some(body.drawn),
                            icon: "body",
                            label: body.body.as_str(),
                            name: true,
                            dim: !lit,
                            ..Row::default()
                        },
                        ..Node::default()
                    },
                );
                if let Some(at) = out.eye_at {
                    crate::scenario::publish_handle(&format!("eye:{row_key}"), at);
                }
                for event in out.events {
                    if let Event::Eye { visible, .. } = event {
                        eyes.push(Eye { view, shown: Shown::Body(body.path.clone(), body.body.clone()), visible });
                    }
                }
            }
        }
    }
}

/// A component's occurrence path in a row key: its ids joined by dots, empty for the design's own bodies.
fn path_key(path: &[u64]) -> String {
    path.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
}

/// The bodies view `view`'s Bodies row lists, read with `drawing.view.inspect` only when the session, the model's
/// revision or the view's source, lists or Shows changed since the last read (#30220). For a view set to "As shown in
/// the design", whose rows fade what the design's eyes hide, any change to what the design shows reads them again: a
/// change of the design's eyes, and also a selection. For any other view, neither reads them again.
fn listed_bodies(app: &mut SolveApp, view: u64, settings: &ResolvedView) -> Option<Arc<[Listed]>> {
    let revision = if settings.shows.value == Shows::Design { app.session.revision } else { app.session.model_revision() };
    let from = ReadFrom {
        revision,
        source: settings.occurrences.value.clone(),
        hide: settings.hide.value.clone(),
        hide_bodies: settings.hide_bodies.value.clone(),
        shows: settings.shows.value,
    };
    let session = app.session.uid;
    if let Some((read_session, read_from, listed)) = app.drawing_workspace.browser_bodies.get(&view)
        && *read_session == session
        && *read_from == from
    {
        return listed.clone();
    }
    let listed: Option<Arc<[Listed]>> = view_bodies::listed(app, view, from.source.as_deref()).map(Arc::from);
    app.drawing_workspace.browser_bodies.insert(view, (session, from, listed.clone()));
    listed
}

/// Run the eyes clicked or dragged over this frame (#30220), in order, each on the view's lists as they are by then, so
/// two eyes of one view in one frame both count. Each eye that changes the lists is one `drawing.view.edit` that sets
/// each of `hide` and `hide_bodies` that changed, so that list is the view's own from then on, as Hide in This View makes
/// it; an eye drag's steps become one undo step when it ends (`crate::browser::eye_drag_frame`). A refusal (a view that
/// would draw nothing) is shown in the status bar and ends the rest.
fn set_eyes(app: &mut SolveApp, eyes: Vec<Eye>) {
    for eye in eyes {
        if let Err(error) = set_eye(app, &eye) {
            app.set_status(error, true);
            break;
        }
    }
}

/// One eye of [`set_eyes`], on view `eye.view`'s lists as the open drawing has them now.
fn set_eye(app: &mut SolveApp, eye: &Eye) -> Result<(), String> {
    let settings =
        app.session.drawing("drawing.inspect").map_err(|error| error.to_string())?.resolve_view(eye.view).map_err(|error| error.to_string())?;
    let Some(listed) = listed_bodies(app, eye.view, &settings) else { return Ok(()) };
    let hide: Vec<Vec<u64>> = settings.hide.value.as_deref().unwrap_or_default().to_vec();
    let hide_bodies: Vec<HiddenBody> = settings.hide_bodies.value.as_deref().unwrap_or_default().to_vec();
    let mut list = view_bodies::bodies(app, &listed, &hide, &hide_bodies);
    match &eye.shown {
        Shown::Component(path) => list.set_component(path, eye.visible),
        Shown::Body(path, name) => {
            for body in list.bodies.iter_mut().filter(|body| body.path == *path && body.body == *name) {
                body.drawn = eye.visible;
            }
        }
    }
    // Each list that the click changes from the view's list as saved, as Edit View's Apply sends it (#30849).
    let (new_hide, new_bodies) = list.changes();
    let mut set = serde_json::Map::new();
    if let Some(new_hide) = new_hide {
        set.insert("hide".into(), serde_json::json!(new_hide));
    }
    if let Some(new_bodies) = new_bodies {
        set.insert("hide_bodies".into(), serde_json::json!(new_bodies));
    }
    if set.is_empty() {
        return Ok(());
    }
    app.run("drawing.view.edit", serde_json::json!({"view": encode(eye.view), "set": set}))
        .map(|_| ())
        .map_err(|error| super::refusal("drawing.view.edit", &error))
}

/// View `id` of the open drawing as the browser calls it, for anything that names a view to the
/// person at the screen: one name for a view everywhere.
pub(crate) fn name_of(app: &SolveApp, id: u64) -> Option<String> {
    let drawing = app.session.drawing("drawing.inspect").ok()?;
    let view = drawing.view(id)?;
    let number = drawing.views.iter().filter(|other| other.sheet == view.sheet).position(|other| other.id == id)? + 1;
    Some(view_name(app, drawing, view, number))
}

pub(crate) fn view_name(app: &SolveApp, drawing: &Drawing, view: &View, number: usize) -> String {
    // What the person named it comes first (#24734).
    if let Some(name) = view.saved_name() {
        return name.to_string();
    }
    given_view_name(app, drawing, view, number)
}

/// What view `view` is called when nobody has named it: the name Edit View's Name field shows
/// greyed out.
pub(crate) fn given_view_name(app: &SolveApp, drawing: &Drawing, view: &View, number: usize) -> String {
    // A view with a label is called what its label says: its name, else what the sheet label
    // calls it (`DETAIL A`, a section `A-A`) in the drawing's language, never nothing.
    if let Some(label) = &view.label {
        if !label.name.is_empty() {
            return label.name.clone();
        }
        let called = view.called(&|text| solidcraft_engine::paper_words::resolve(&drawing.language, text));
        if let Some(called) = called.map(|called| called.trim().to_string()).filter(|called| !called.is_empty() && called != "-") {
            return called;
        }
    }
    if matches!(view.kind, ViewKind::Base { .. } | ViewKind::Projected { .. })
        && let Ok(resolved) = drawing.resolve_view(view.id)
        && let Some(named) = NamedView::ALL.into_iter().find(|named| named.basis().normal() == resolved.basis.normal())
    {
        let key = match named {
            NamedView::Front => "cmd.view_front",
            NamedView::Back => "cmd.view_back",
            NamedView::Top => "cmd.view_top",
            NamedView::Bottom => "cmd.view_bottom",
            NamedView::Left => "cmd.view_left",
            NamedView::Right => "cmd.view_right",
            _ => "cmd.view_isometric",
        };
        return app.tr_by_id(key).to_string();
    }
    tr!("ui.drawing_browser_view", number = &number.to_string())
}

pub(super) fn show_attention(app: &mut SolveApp, ui: &mut egui::Ui) {
    if app.session.drawing("drawing.inspect").is_err() {
        super::invalidate_status(app);
        return;
    }
    super::refresh_status_if_needed(app);
    ui.push_id("drawing_attention_status", |ui| {
        if let Some(error) = &app.drawing_workspace.status_error {
            ui_kit::section_heading(ui, solidcraft_ui_text::tr("ui.drawing_attention.title"));
            ui_kit::text(
                ui,
                &solidcraft_ui_text::format("ui.drawing_attention.status_error", &[("error", error)]),
                Text::Note("drawing_attention_status_error"),
            );
        } else if let Some(snapshot) = app.drawing_workspace.status_controller.snapshot().cloned() {
            // Use the same sheet and browser labels the drawing already displays.
            // Leave unknown locations unnamed rather than inventing a location.
            let mut dimension_names = std::collections::BTreeMap::new();
            let mut view_names = std::collections::BTreeMap::new();
            let mut sheet_names = std::collections::BTreeMap::new();
            if let Ok(drawing) = app.session.drawing("drawing.inspect") {
                for sheet in &drawing.sheets {
                    sheet_names.insert(solidcraft_engine::doc::ids::encode(sheet.id), sheet.name.clone());
                    let objects = drawing.on_sheet(sheet.id);
                    for (index, id) in objects.dimensions.iter().enumerate() {
                        dimension_names.insert(
                            solidcraft_engine::doc::ids::encode(*id),
                            solidcraft_ui_text::format("ui.drawing_browser_dimension", &[("number", &(index + 1).to_string())]),
                        );
                    }
                    for (index, id) in objects.views.iter().enumerate() {
                        if let Some(view) = drawing.views.iter().find(|view| view.id == *id) {
                            view_names.insert(solidcraft_engine::doc::ids::encode(*id), view_name(app, drawing, view, index + 1));
                        }
                    }
                }
            }
            crate::drawing_attention_card::show(ui, &snapshot, &dimension_names, &view_names, &sheet_names);
            // Match world keys through the document's own naming API; never decode or alter a pick.
            let mut body_names = std::collections::BTreeMap::new();
            if !snapshot.dimensions.is_empty() {
                let doc = &app.session.doc;
                let model = app.session.model.state();
                for (component, path, _) in doc.placements() {
                    for body in model.bodies.iter().filter(|body| doc.model_body_component(body) == component) {
                        let key = doc.world_body_name(&model, &body.name, component, &path);
                        if key == body.name && key.contains("@occ[") {
                            // A real source name may contain the reserved marker.
                            body_names.insert(key, body.name.clone());
                        } else if key.contains("@occ[") {
                            let names = path
                                .iter()
                                .filter_map(|id| doc.occurrences.iter().find(|o| o.id == *id))
                                .map(|o| o.name.as_str())
                                .collect::<Vec<_>>();
                            body_names.insert(key, format!("{} ({})", body.name, names.join("/")));
                        }
                    }
                }
            }
            let selection = app.session.selection.clone();
            let mut repair_state = std::mem::take(&mut app.drawing_workspace.repair_ui);
            let repaired =
                crate::drawing_repair_ui::show(ui, &selection, &mut repair_state, &snapshot, &dimension_names, &body_names, |command, args| {
                    app.run(command, args).map_err(|error| error.to_string())
                });
            app.drawing_workspace.repair_ui = repair_state;
            if repaired {
                super::invalidate_status(app);
            }
            ui.separator();
            if ui_kit::button(ui, solidcraft_ui_text::tr_label("Check Drawing"), ui_kit::Button::Normal).clicked() {
                super::run_for_the_sheet(app, "drawing.check.planned");
            }
            if !repaired && ui_kit::button(ui, solidcraft_ui_text::tr_label("Update"), ui_kit::Button::Normal).clicked() {
                super::update_from_attention(app);
                return;
            }
            if !repaired
                && snapshot.dimensions_needing_attention() == 0
                && !snapshot.held
                && snapshot.waiting_views == 0
                && snapshot.warnings.is_empty()
                && ui_kit::button(ui, solidcraft_ui_text::tr("ui.drawing_export.title"), ui_kit::Button::Normal).clicked()
            {
                app.start("drawing.export");
            }
        }
    });
}
