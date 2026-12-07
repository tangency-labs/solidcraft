//! Classic placements of the selection filter inside the ribbon and navigation menus.
use crate::Item;
use crate::menu::MenuActivation;
use solidcraft_ui_intent::{Action, Availability, Described, Node, NodeKind};
use solidcraft_ui_text::tr_by_id;

use super::super::text::{label, reason, resolve};

#[derive(Clone, Copy)]
pub enum Placement {
    Ribbon,
    Navigation,
}

fn actions(root: &Node) -> impl Iterator<Item = (&str, &Node, &Action)> {
    let children = match &root.kind {
        NodeKind::Group { children, .. } => children.as_slice(),
        _ => &[],
    };
    children.iter().filter_map(|node| match &node.kind {
        NodeKind::Action(action) if action.availability != Availability::Hidden => Some((node.id.as_str().rsplit('/').next()?, node, action)),
        _ => None,
    })
}

fn row(module: &Described, node: &Node, action: &Action, id: &str) -> Item {
    let mut item = Item::action(id, &resolve(&action.label), action.icon.as_ref().map_or("", |icon| &icon.0))
        .off_because(reason(&action.availability))
        .alias(&format!("intent:{}", node.id));
    item.checked = action.checked;
    item.activation = Some(std::sync::Arc::new(MenuActivation { node: node.id.clone(), instance: module.instance.clone() }));
    item
}

/// The ribbon uses longer sketch labels because it has no Sketch section heading.
fn ribbon(module: &Described) -> Vec<Item> {
    let mut rows = vec![Item::heading(&label(&module.root))];
    for (key, node, action) in actions(&module.root) {
        let mut item = if let Some(mode) = key.strip_prefix("toggle:") {
            row(module, node, action, &format!("selection_mode:{mode}"))
        } else if let Some(filter) = key.strip_prefix("filter:") {
            let mut item = row(module, node, action, &format!("selection_filter:{filter}"));
            if let Some(long) = &action.help {
                item.label = resolve(long);
            }
            item
        } else if key == "lasso" {
            row(module, node, action, "selection_lasso")
        } else {
            continue;
        };
        item.keep_open = true;
        rows.push(item);
    }
    rows
}

fn navigation(module: &Described) -> Vec<Item> {
    let mut rows = vec![Item::heading(tr_by_id("navbar.selection.heading"))];
    let mut filters = vec![Item::heading(tr_by_id("navbar.filters_solid"))];
    let mut off = 0;
    for (key, node, action) in actions(&module.root) {
        if let Some(mode) = key.strip_prefix("mode:") {
            if mode == "sketch" {
                rows.push(Item::sep());
            }
            let mut item = row(module, node, action, mode).alias(&format!("nav:selection:{mode}"));
            item.selected = action.checked == Some(true);
            item.radio = true;
            rows.push(item);
        } else if let Some(filter) = key.strip_prefix("filter:") {
            if filter == "sketch" {
                filters.extend([Item::sep(), Item::heading(tr_by_id("navbar.filters_sketch"))]);
            }
            let mut item = row(module, node, action, key).alias(&format!("nav:{key}"));
            item.indent = usize::from(matches!(filter, "sketch_curves" | "sketch_points"));
            off += usize::from(action.checked == Some(false));
            filters.push(item);
        } else if let Some(shape) = key.strip_prefix("shape:") {
            let id = if shape == "rectangle" {
                filters.extend([Item::sep(), Item::heading(tr_by_id("navbar.filters_shape"))]);
                "shape:0"
            } else {
                "shape:1"
            };
            let mut item = row(module, node, action, id).alias(&format!("nav:{key}"));
            item.radio = true;
            item.keep_open = true;
            filters.push(item);
        } else if key == "reset" {
            filters.extend([Item::sep(), row(module, node, action, "filters_reset").alias("nav:filter:reset")]);
        }
    }
    let mut submenu = Item::submenu("pick_filters", tr_by_id("navbar.pick_filters"), "filter", filters).alias("nav:selection:pick_filters");
    submenu.keep_open = true;
    if off > 0 {
        submenu.shortcut = solidcraft_ui_text::format("navbar.filters_off", &[("count", &off.to_string())]);
    }
    rows.extend([Item::sep(), submenu]);
    rows
}

pub fn items(module: &Described, placement: Placement) -> Vec<Item> {
    match placement {
        Placement::Ribbon => ribbon(module),
        Placement::Navigation => navigation(module),
    }
}
