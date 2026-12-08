//! Drawing objects presented through the shared Browser.
use egui::{Id, Rect};
use solidcraft_engine::doc::drawing::{
    Drawing, Sheet, table,
    view::{View, ViewKind},
};
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::geom::{PlaneGeom, drawing_view::NamedView};
use solidcraft_theme::Tokens;
use std::collections::HashMap;

use crate::SolveApp;
use crate::ui_kit::{
    Mark, Row, Text,
    browser::{Event, Node, NodeMenu, RowOut, Rows},
};

use super::{MenuRow, active_sheet, edit_object, open_sheet_menu, select_sheet};

pub(crate) fn show(app: &mut SolveApp, rows: &mut Rows<'_>) {
    let t = Tokens::get();
    rows.ui().add_space(t.space_4);
    picker(app, rows.ui());
    if let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() {
        let key = format!("drawing:browser:{}", encode(drawing.id));
        let item = Row { icon: "ws_drawing", label: &drawing.name, name: true, ..Row::default() };
        let (open, menu_at) = branch(app, rows, &key, item, true, NodeMenu::Host);
        if let Some(at) = menu_at {
            open_sheet_menu(app, drawing.id, MenuRow::Drawing, Rect::from_min_max(at, at));
        }
        if open {
            let active = active_sheet(app);
            for sheet in &drawing.sheets {
                show_sheet(app, rows, &drawing, sheet, active == Some(sheet.id));
            }
        }
    } else {
        crate::ui_kit::text(rows.ui(), app.tr_label("No drawing objects"), Text::Note("drawing_objects"));
    }

    let label = app.tr_label("Source design").to_string();
    if branch(app, rows, "drawing:browser:source", Row { icon: "ws_design", label: &label, name: true, ..Row::default() }, false, NodeMenu::None).0 {
        let name = app.session.doc.name.clone();
        let node = row(
            rows,
            "drawing:browser:source-design",
            Row { depth: 1, icon: "ws_design", label: &name, name: true, ..Row::default() },
            NodeMenu::None,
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

fn row(rows: &mut Rows<'_>, key: &str, row: Row<'_>, menu: NodeMenu<'_>) -> RowOut {
    let publish = matches!(menu, NodeMenu::Host);
    let result = rows.row(Node { id: crate::browser::node_id(key), key, row, menu, ..Node::default() });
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

/// A folding row: whether it is open, and where its menu was asked for, if it was.
fn branch(app: &SolveApp, rows: &mut Rows<'_>, key: &str, mut item: Row<'_>, default_open: bool, menu: NodeMenu<'_>) -> (bool, Option<egui::Pos2>) {
    let id = fold_id(app, rows, key);
    let mut open = rows.ui().data(|data| data.get_temp::<bool>(id)).unwrap_or(default_open);
    item.fold = Some(open);
    let mut menu_at = None;
    for event in row(rows, key, item, menu).events {
        match event {
            Event::Fold { open: next, .. } => {
                rows.ui().data_mut(|data| data.insert_temp(id, next));
                open = next;
            }
            Event::Menu { at, .. } => menu_at = Some(at),
            _ => {}
        }
    }
    (open, menu_at)
}

fn show_sheet(app: &mut SolveApp, rows: &mut Rows<'_>, drawing: &Drawing, sheet: &Sheet, selected: bool) {
    let key = format!("drawing:browser:sheet:{}", encode(sheet.id));
    let id = fold_id(app, rows, &key);
    let mut open = rows.ui().data(|data| data.get_temp::<bool>(id)).unwrap_or(selected);
    let hit = row(
        rows,
        &key,
        Row {
            depth: 1,
            fold: Some(open),
            icon: "ws_drawing",
            label: &sheet.name,
            name: true,
            selected,
            mark: if selected { Mark::Here } else { Mark::None },
            ..Row::default()
        },
        NodeMenu::Host,
    );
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
            Event::Menu { at, .. } => open_sheet_menu(app, drawing.id, MenuRow::Sheet(sheet.id), Rect::from_min_max(at, at)),
            _ => {}
        }
    }
    if open {
        show_objects(app, rows, drawing, sheet, &key);
    }
}

fn show_objects(app: &mut SolveApp, rows: &mut Rows<'_>, drawing: &Drawing, sheet: &Sheet, key: &str) {
    for (kind, label, icon, present) in [
        ("paper", "ui.drawing_browser_sheet_border", "", true),
        ("border", "ui.drawing_browser_drawing_border", "", sheet.border.is_some()),
        ("title-block", "ui.drawing_browser_title_block", "drawing_edit_table", sheet.title_block.is_some()),
    ] {
        if present {
            let label = app.tr_by_id(label).to_string();
            let row_key = format!("{key}:{kind}");
            let hit = row(rows, &row_key, Row { depth: 2, label: &label, icon, name: true, ..Row::default() }, NodeMenu::None);
            // The title block opens its window, as a view's row opens its options.
            if kind == "title-block" {
                if let Some(rect) = hit.rect {
                    crate::scenario::publish_target(&row_key, rect);
                }
                if hit.events.iter().any(|event| matches!(event, Event::Open(_))) {
                    select_sheet(app, sheet.id);
                    super::title_block::open(app, sheet.id);
                }
            }
        }
    }

    show_views(app, rows, drawing, sheet.id, key);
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
            let (label, editor) = match table_kind {
                Some(table::Kind::PartsList(_)) => (tr!(app, "ui.drawing_browser_parts_list").to_string(), Some("parts_list")),
                Some(table::Kind::Revision) => (tr!(app, "ui.drawing_browser_revision_table").to_string(), None),
                None => {
                    let msg = format!("ui.drawing_browser_{kind}");
                    let label = solidcraft_ui_text::format(&msg, &[("number", &(index + 1).to_string())]);
                    (label, matches!(kind, "dimension" | "note").then_some(kind))
                }
            };
            let hit = row(
                rows,
                &format!("{key}:{kind}:{}", encode(object)),
                Row { depth: 2, label: &label, icon, name: true, selected: picked(app, drawing, object), ..Row::default() },
                NodeMenu::Host,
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

fn show_views(app: &mut SolveApp, rows: &mut Rows<'_>, drawing: &Drawing, sheet: u64, key: &str) {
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
        let open = rows.ui().data(|data| data.get_temp::<bool>(id)).unwrap_or(true);
        let label = view_name(app, drawing, view, number);
        let hit = row(
            rows,
            &key,
            Row {
                depth,
                fold: nested.as_ref().map(|_| open),
                icon: "drawing_base_view",
                label: &label,
                name: true,
                selected: picked(app, drawing, view.id),
                ..Row::default()
            },
            NodeMenu::Host,
        );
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
        if open && let Some(nested) = nested {
            stack.extend(nested.into_iter().rev().map(|(number, view)| ((depth + 1).min(5), number, view)));
        }
    }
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
    // A view with a label is called what its label says: its name, else its words and letter
    // (`DETAIL A`), never nothing.
    if let Some(label) = &view.label {
        if !label.name.is_empty() {
            return label.name.clone();
        }
        let called = format!("{} {}", label.words, label.letter);
        if !called.trim().is_empty() {
            return called.trim().to_string();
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
